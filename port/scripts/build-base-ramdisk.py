#!/usr/bin/env python3
"""Build a clean, minimal Android 17 recovery base ramdisk (cpio.gz) for TB371FC ACK 6.18.65.

This script runs on the build server (e.g. MatPool) using files extracted from
the matched TB371FC ColorOS 17 partitions and never modifies any device or
protected partition. It verifies a complete recursive DT_NEEDED closure (zero
missing shared libraries) for both the system binaries (plus the target
`skyward` binary) and `adbd` (keeping `adbd`'s private APEX libraries isolated
under `/system/adbd/lib64`, outside `/apex`, because ColorOS 17 `init` mounts
a fresh `MS_NOEXEC` tmpfs over `/apex` during second-stage startup).
"""

from __future__ import annotations

import argparse
import gzip
import os
import re
import stat
import subprocess
import sys
from collections import deque
from pathlib import Path

SYS_BINARIES = [
    "init",
    "servicemanager",
    "logd",
    "logcat",
    "sh",
    "toybox",
    "toolbox",
    "e2fsck",
    "fsck.f2fs",
    "make_f2fs",
    "mke2fs",
    "mkfs.erofs",
    "sgdisk",
]

TOOLBOX_APPLETS = [
    "getevent",
    "getprop",
    "modprobe",
    "setprop",
    "start",
    "stop",
]

TOYBOX_CANDIDATES = [
    "acpi", "base64", "basename", "blkid", "blockdev", "cal", "cat", "chcon",
    "chgrp", "chmod", "chown", "chroot", "cksum", "clear", "cmp", "comm", "cp",
    "cpio", "cut", "date", "dd", "devmem", "df", "diff", "dirname", "dmesg",
    "dos2unix", "du", "echo", "egrep", "env", "expand", "expr", "fallocate",
    "false", "fgrep", "file", "find", "flock", "fmt", "free", "fsync",
    "getconf", "getenforce", "getopt", "grep", "groups", "gunzip", "gzip",
    "head", "hostname", "hwclock", "i2cdetect", "i2cdump", "i2cget", "i2cset",
    "iconv", "id", "ifconfig", "inotifyd", "insmod", "install", "ionice",
    "iorenice", "iotop", "kill", "killall", "ln", "load_policy", "log",
    "logname", "losetup", "ls", "lsattr", "lsmod", "lsof", "lspci", "lsusb",
    "md5sum", "microcom", "mkdir", "mkfifo", "mknod", "mkswap", "mktemp",
    "modinfo", "more", "mount", "mountpoint", "mv", "nc", "netcat", "netstat",
    "nice", "nl", "nohup", "nproc", "nsenter", "od", "paste", "patch", "pgrep",
    "pidof", "ping", "ping6", "pkill", "pmap", "printenv", "printf", "prlimit",
    "ps", "pwd", "pwdx", "readelf", "readlink", "realpath", "renice",
    "restorecon", "rev", "rfkill", "rm", "rmdir", "rmmod", "route", "rtcwake",
    "runcon", "sed", "sendevent", "seq", "setenforce", "setfattr", "setsid",
    "sha1sum", "sha256sum", "sha384sum", "sha512sum", "sleep", "sort", "split",
    "stat", "strings", "stty", "swapoff", "swapon", "sync", "sysctl", "tac",
    "tail", "tar", "taskset", "tee", "test", "time", "timeout", "top", "touch",
    "tr", "traceroute", "true", "truncate", "tty", "ulimit", "umount", "uname",
    "uniq", "unix2dos", "unlink", "unshare", "uptime", "usleep", "uudecode",
    "uuencode", "uuidgen", "vi", "vmstat", "watch", "wc", "which", "whoami",
    "xargs", "xxd", "yes", "zcat",
]

DIRS = [
    "apex",
    "bootstrap-apex",
    "cache",
    "config",
    "data",
    "debug_ramdisk",
    "dev",
    "dev/binderfs",
    "dev/socket",
    "dev/usb-ffs",
    "dev/usb-ffs/adb",
    "dev/usb-ffs/mtp",
    "first_stage_ramdisk",
    "linkerconfig",
    "metadata",
    "mnt",
    "mnt/odm",
    "mnt/product",
    "mnt/system",
    "mnt/system_ext",
    "mnt/vendor",
    "odm",
    "proc",
    "product",
    "sbin",
    "sdcard",
    "second_stage_resources",
    "sideload",
    "skyward",
    "skyward/modules",
    "skyward/wlan-lib",
    "skyward/run",
    "sys",
    "system",
    "system/adbd",
    "system/adbd/bin",
    "system/adbd/etc",
    "system/adbd/lib64",
    "system/bin",
    "system/bin/bootstrap",
    "system/etc",
    "system/etc/init",
    "system/etc/init/hw",
    "system/etc/selinux",
    "system/etc/vintf",
    "system/lib64",
    "system/lib64/bootstrap",
    "system_ext",
    "system_ext/etc",
    "system_ext/etc/selinux",
    "tmp",
    "vendor",
    "vendor/etc",
    "vendor/etc/selinux",
    "vendor/etc/vintf",
]

ADBD_RC = """\
service adbd /system/adbd/bin/adbd
    class core
    socket adbd seqpacket 660 system system
    disabled
    seclabel u:r:adbd:s0
    user root
    setenv LD_LIBRARY_PATH /system/adbd/lib64:/system/lib64
    restart_period 3
"""

SERVICEMANAGER_RC = """\
service servicemanager /system/bin/servicemanager
    class core animation
    seclabel u:r:servicemanager:s0
    user system
    group system readproc
    file /dev/kmsg w
    onrestart setprop servicemanager.ready false
    shutdown critical
"""

LOGD_RC = """\
service logd /system/bin/logd
    socket logd stream 0666 logd logd
    socket logdr seqpacket 0666 logd logd
    socket logdw dgram+passcred 0222 logd logd
    file /proc/kmsg r
    file /dev/kmsg w
    user logd
    group logd system package_info readproc
    capabilities SYSLOG AUDIT_CONTROL
    priority 10
    seclabel u:r:logd:s0
    onrestart setprop logd.ready false

on fs
    write /dev/event-log-tags "# content owned by logd\\n"
    chown logd logd /dev/event-log-tags
    chmod 0644 /dev/event-log-tags
"""

ADBD_ETC_FILES = [
    "aconfig_flags.pb",
    "flag.info",
    "flag.map",
    "flag.val",
    "package.map",
]

BOOTSTRAP_LIBS = ["libc.so", "libdl.so", "libdl_android.so", "libm.so"]

SELINUX_PLAT_KEEP = [
    "bug_map",
    "plat_file_contexts",
    "plat_hwservice_contexts",
    "plat_keystore2_key_contexts",
    "plat_mac_permissions.xml",
    "plat_property_contexts",
    "plat_seapp_contexts",
    "plat_sepolicy_and_mapping.sha256",
    "plat_service_contexts",
    "plat_tee_service_contexts",
]


def read_needed(readelf: str, path: Path) -> list[str]:
    out = subprocess.check_output(
        [readelf, "-d", str(path)], text=True, stderr=subprocess.DEVNULL
    )
    return re.findall(r"\(NEEDED\)\s+Shared library:\s+\[([^\]]+)\]", out)


def resolve_closure(
    readelf: str, roots: list[tuple[str, Path]], search_dirs: list[Path]
) -> tuple[dict[str, Path], dict[str, str]]:
    queue: deque[tuple[str, str]] = deque()
    for label, path in roots:
        for lib in read_needed(readelf, path):
            queue.append((label, lib))
    resolved: dict[str, Path] = {}
    missing: dict[str, str] = {}
    while queue:
        owner, name = queue.popleft()
        if name in resolved or name in missing:
            continue
        found = None
        for d in search_dirs:
            cand = d / name
            if cand.exists() and not cand.is_dir():
                found = cand
                break
        if found is None:
            missing[name] = owner
            continue
        resolved[name] = found
        for lib in read_needed(readelf, found):
            if lib not in resolved and lib not in missing:
                queue.append((name, lib))
    return resolved, missing


def detect_toybox_applets(toybox_path: Path) -> list[str]:
    data = toybox_path.read_bytes()
    strs = set(m.decode("ascii") for m in re.findall(rb"(?<=\x00)([a-z0-9_]+)(?=\x00)", data))
    return [a for a in TOYBOX_CANDIDATES if a in strs]


class CpioBuilder:
    def __init__(self) -> None:
        self.entries: dict[str, tuple[int, int, int, bytes]] = {}

    def _check_new(self, name: str) -> None:
        name = name.lstrip("/")
        if not name or name.startswith("twres") or name == "FFiles":
            raise ValueError(f"invalid or forbidden ramdisk entry: {name!r}")

    def add_dir(self, name: str, mode: int = 0o755, uid: int = 0, gid: int = 0) -> None:
        name = name.lstrip("/")
        self._check_new(name)
        self.entries[name] = (stat.S_IFDIR | mode, uid, gid, b"")

    def add_file(self, name: str, data: bytes, mode: int = 0o644, uid: int = 0, gid: int = 0) -> None:
        name = name.lstrip("/")
        self._check_new(name)
        self.entries[name] = (stat.S_IFREG | mode, uid, gid, data)

    def add_symlink(self, name: str, target: str, uid: int = 0, gid: int = 0) -> None:
        name = name.lstrip("/")
        self._check_new(name)
        self.entries[name] = (stat.S_IFLNK | 0o777, uid, gid, target.encode("utf-8"))

    def has(self, name: str) -> bool:
        return name.lstrip("/") in self.entries

    def encode_newc(self) -> bytes:
        chunks: list[bytes] = []
        ino = 1
        for name in sorted(self.entries):
            mode, uid, gid, data = self.entries[name]
            name_b = name.encode("utf-8") + b"\x00"
            nlink = 2 if stat.S_ISDIR(mode) else 1
            header = (
                f"070701"
                f"{ino:08x}{mode:08x}{uid:08x}{gid:08x}"
                f"{nlink:08x}{0:08x}{len(data):08x}"
                f"{0:08x}{0:08x}{0:08x}{0:08x}"
                f"{len(name_b):08x}{0:08x}"
            ).encode("ascii")
            ino += 1
            chunks.append(header)
            chunks.append(name_b)
            pad = (-len(header) - len(name_b)) % 4
            if pad:
                chunks.append(b"\x00" * pad)
            if data:
                chunks.append(data)
                dpad = (-len(data)) % 4
                if dpad:
                    chunks.append(b"\x00" * dpad)

        trailer_name = b"TRAILER!!!\x00"
        trailer_hdr = (
            f"070701{0:08x}{0:08x}{0:08x}{0:08x}"
            f"{1:08x}{0:08x}{0:08x}"
            f"{0:08x}{0:08x}{0:08x}{0:08x}"
            f"{len(trailer_name):08x}{0:08x}"
        ).encode("ascii")
        chunks.append(trailer_hdr)
        chunks.append(trailer_name)
        tpad = (-len(trailer_hdr) - len(trailer_name)) % 4
        if tpad:
            chunks.append(b"\x00" * tpad)
        # Pad archive tail to 512 bytes for standard cpio conventions
        raw = b"".join(chunks)
        tail = (-len(raw)) % 512
        if tail:
            raw += b"\x00" * tail
        return raw


def add_charger(cpio: CpioBuilder, charger: Path) -> None:
    # recovery-v2 inherits only missing entries. Keep the boot modules.load
    # and its original basename so stage-0 loads the replacement exactly once.
    for directory in ("lib", "lib/modules", "lib/modules/pm8150b"):
        cpio.add_dir(directory)
    cpio.add_file("lib/modules/pm8150b/qcom_pm8150b_charger.ko", charger.read_bytes())


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--sys-root", type=Path, required=True)
    ap.add_argument("--vnd-root", type=Path, required=True)
    ap.add_argument("--adbd-root", type=Path, required=True)
    ap.add_argument("--extra-root", type=Path, required=True)
    ap.add_argument("--sepolicy", type=Path, required=True)
    ap.add_argument("--charger", type=Path, required=True, help="Verified PM8150B v7 module")
    ap.add_argument(
        "--vendor-modules-dir",
        type=Path,
        default=None,
        help="Optional directory containing matched #2 kernel tb371fc_qseecom_compat.ko and sg.ko",
    )
    ap.add_argument("--init-rc", type=Path, required=True)
    ap.add_argument("--prop-default", type=Path, required=True)
    ap.add_argument("--skyward-bin", type=Path, required=True)
    ap.add_argument("--readelf", required=True)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()

    if str(args.out).startswith("/dev"):
        sys.exit(f"refusing to write directly to device path: {args.out}")

    sys_dir = args.sys_root / "system"
    sys_ext_lib = args.extra_root / "sys_ext" / "lib64"
    bootstrap_lib = sys_dir / "lib64" / "bootstrap"

    # 1. Verify complete DT_NEEDED closure for SYS binaries + target skyward binary
    sys_roots = [(name, sys_dir / "bin" / name) for name in SYS_BINARIES]
    sys_roots.append(("skyward", args.skyward_bin))
    for label, p in sys_roots:
        if not p.is_file():
            sys.exit(f"ERROR: missing binary {label}: {p}")
    sys_libs, sys_missing = resolve_closure(
        args.readelf, sys_roots, [sys_dir / "lib64", sys_ext_lib, bootstrap_lib]
    )
    if sys_missing:
        sys.exit(f"ERROR: missing SYS shared libraries: {sys_missing}")

    # 2. Verify complete DT_NEEDED closure for adbd (APEX private libs preferred)
    adbd_bin = args.adbd_root / "bin" / "adbd"
    adbd_libs, adbd_missing = resolve_closure(
        args.readelf,
        [("adbd", adbd_bin)],
        [args.adbd_root / "lib64", sys_dir / "lib64", bootstrap_lib],
    )
    if adbd_missing:
        sys.exit(f"ERROR: missing ADBD shared libraries: {adbd_missing}")

    c = CpioBuilder()
    add_charger(c, args.charger)
    for d in DIRS:
        mode = 0o777 if d == "tmp" else (0o775 if d == "dev/usb-ffs" else (0o770 if d.startswith("dev/usb-ffs/") else 0o755))
        c.add_dir(d, mode=mode)

    # Top-level symlinks
    c.add_symlink("init", "/system/bin/init")
    c.add_symlink("etc", "/system/etc")
    c.add_symlink("sbin/sh", "/system/bin/sh")

    # System binaries
    for name in SYS_BINARIES:
        c.add_file(f"system/bin/{name}", (sys_dir / "bin" / name).read_bytes(), mode=0o755)
    c.add_file(
        "system/bin/bootstrap/linker64",
        (sys_dir / "bin" / "bootstrap" / "linker64").read_bytes(),
        mode=0o755,
    )
    c.add_file("system/bin/reboot", (Path(__file__).resolve().parents[1] / "init/reboot").read_bytes(), mode=0o755)
    c.add_file("skyward/prepare-vendor.sh", (Path(__file__).resolve().parents[1] / "init/prepare-vendor.sh").read_bytes(), mode=0o750)
    # Bundle matched #2 kernel qseecom/sg modules inside recovery ramdisk so
    # Data decryption and boot@1.1 slot control remain working even when the
    # installed OS updates /vendor/lib/modules for a newer kernel build.
    mod_candidates = [
        args.vendor_modules_dir,
        args.charger.parent,
        args.vnd_root / "lib" / "modules",
    ]
    for mod_name in ("tb371fc_qseecom_compat.ko", "sg.ko"):
        for d in mod_candidates:
            if d is not None and (d / mod_name).is_file():
                c.add_file(f"skyward/modules/{mod_name}", (d / mod_name).read_bytes(), mode=0o644)
                break
    c.add_symlink("system/bin/ueventd", "init")
    c.add_symlink("skyward/wlan-lib/libc++.so", "/system/lib64/libc++.so")
    c.add_symlink("skyward/wlan-lib/libbase.so", "/apex/com.android.vndk.v30/lib64/libbase.so")
    c.add_symlink("skyward/wlan-lib/libcrypto.so", "/apex/com.android.vndk.v30/lib64/libcrypto.so")
    c.add_symlink("skyward/wlan-lib/libssl.so", "/apex/com.android.vndk.v30/lib64/libssl.so")
    c.add_symlink("system/bin/linker64", "/system/bin/bootstrap/linker64")
    c.add_symlink("system/bin/adbd", "/system/adbd/bin/adbd")
    c.add_symlink("system/bin/fsck.ext4", "e2fsck")
    c.add_symlink("system/bin/mkfs.ext4", "mke2fs")
    c.add_symlink("system/bin/mkfs.f2fs", "make_f2fs")

    # Toolbox and toybox symlinks (never overwrite standalone binaries)
    for app in TOOLBOX_APPLETS:
        dst = f"system/bin/{app}"
        if not c.has(dst):
            c.add_symlink(dst, "toolbox")
    toybox_applets = detect_toybox_applets(sys_dir / "bin" / "toybox")
    for app in toybox_applets:
        dst = f"system/bin/{app}"
        if not c.has(dst):
            c.add_symlink(dst, "toybox")

    # Bootstrap bionic libraries + symlinks in /system/lib64
    for lib in BOOTSTRAP_LIBS:
        c.add_file(f"system/lib64/bootstrap/{lib}", (bootstrap_lib / lib).read_bytes(), mode=0o644)
        c.add_symlink(f"system/lib64/{lib}", f"bootstrap/{lib}")

    # Pruned SYS shared libraries (non-bootstrap), plus any system-side libraries
    # required by adbd that do not live inside the adbd APEX.
    for lib, src in sorted(adbd_libs.items()):
        if args.adbd_root not in src.parents and lib not in BOOTSTRAP_LIBS and lib not in sys_libs:
            sys_libs[lib] = src
    # Keep the matching system SSL and crypto libraries together for init-managed services.
    for name in ("libssl.so", "libcrypto.so", "libnetd_client.so"):
        sys_libs[name] = sys_dir / "lib64" / name
    for lib, src in sorted(sys_libs.items()):
        if lib in BOOTSTRAP_LIBS:
            continue
        c.add_file(f"system/lib64/{lib}", src.read_bytes(), mode=0o644)

    # Isolated adbd runtime outside /apex (which init shadows with MS_NOEXEC tmpfs)
    c.add_file("system/adbd/bin/adbd", adbd_bin.read_bytes(), mode=0o755)
    apex_private_libs = sorted(k for k, v in adbd_libs.items() if args.adbd_root in v.parents)
    for lib in apex_private_libs:
        c.add_file(
            f"system/adbd/lib64/{lib}",
            adbd_libs[lib].read_bytes(),
            mode=0o644,
        )
    for name in ADBD_ETC_FILES:
        src = args.adbd_root / "etc" / name
        if src.is_file():
            c.add_file(f"system/adbd/etc/{name}", src.read_bytes(), mode=0o644)

    # Pre-seed linkerconfig so init-launched enforcing services (adbd and vendor HALs)
    # resolve their private libraries even when AT_SECURE ignores LD_LIBRARY_PATH.
    ld_config = (
        "dir.vendor = /vendor/bin/hw\n"
        "dir.adbd = /system/adbd/bin\n"
        "dir.system = /system/bin\n"
        "dir.system = /system_ext/bin\n"
        "\n"
        "[adbd]\n"
        "namespace.default.isolated = false\n"
        "namespace.default.search.paths = /system/adbd/lib64:/system/lib64\n"
        "\n"
        "[vendor]\n"
        "namespace.default.isolated = false\n"
        "namespace.default.search.paths = /skyward/wlan-lib:/vendor/lib64:/system/lib64:/apex/com.android.vndk.v30/lib64:/system_ext/lib64:/mnt/system/system/lib64:/apex/com.android.i18n/lib64\n"
        "\n"
        "[system]\n"
        "namespace.default.isolated = false\n"
        "namespace.default.search.paths = /system/lib64:/system_ext/lib64:/vendor/lib64\n"
    )
    c.add_file("skyward/ld.config.txt", ld_config.encode("utf-8"), mode=0o644)

    # Init configs and default props
    c.add_file("prop.default", args.prop_default.read_bytes(), mode=0o644)
    c.add_file("system/etc/init/hw/init.rc", args.init_rc.read_bytes(), mode=0o644)
    hal = (Path(__file__).resolve().parents[1] / "init/skyward-hal.rc").read_bytes()
    c.add_file("system/etc/init/skyward-hal.rc", hal, mode=0o644)
    controls = b"".join(
        b"ctl.start$" + name + b" u:object_r:skyward_service_start_prop:s0 exact string\n"
        + b"ctl.stop$" + name + b" u:object_r:skyward_service_start_prop:s0 exact string\n"
        for name in re.findall(rb"^service (sky-[a-z]+) ", hal, re.M)
    )
    c.add_file("system/etc/init/adbd.rc", ADBD_RC.encode("utf-8"), mode=0o644)
    c.add_file("system/etc/init/servicemanager.rc", SERVICEMANAGER_RC.encode("utf-8"), mode=0o644)
    c.add_file("system/etc/init/logd.rc", LOGD_RC.encode("utf-8"), mode=0o644)
    c.add_file("system/etc/cgroups.json", (sys_dir / "etc" / "cgroups.json").read_bytes(), mode=0o644)

    # ueventd, passwd/group, VINTF, fstabs
    c.add_file("system/etc/ueventd.rc", (args.extra_root / "sys/etc/ueventd.rc").read_bytes(), mode=0o644)
    c.add_file("system/etc/vintf/manifest.xml", (args.extra_root / "sys/etc/vintf/manifest.xml").read_bytes(), mode=0o644)
    c.add_file("system/etc/recovery.fstab", (args.vnd_root / "etc/fstab.tb371fc").read_bytes(), mode=0o644)
    c.add_file("vendor/fstab0", (args.vnd_root / "fstab0").read_bytes(), mode=0o644)
    c.add_file("vendor/etc/fstab.tb371fc", (args.vnd_root / "etc/fstab.tb371fc").read_bytes(), mode=0o644)
    c.add_file("vendor/etc/fstab.qcom", (args.vnd_root / "etc/fstab.qcom").read_bytes(), mode=0o644)
    c.add_file("vendor/etc/ueventd.rc", (args.extra_root / "vnd/etc/ueventd.rc").read_bytes(), mode=0o644)
    c.add_file("vendor/etc/passwd", (args.extra_root / "vnd/etc/passwd").read_bytes(), mode=0o644)
    c.add_file("vendor/etc/group", (args.extra_root / "vnd/etc/group").read_bytes(), mode=0o644)
    c.add_file("vendor/etc/vintf/manifest.xml", (args.extra_root / "vnd/etc/vintf/manifest.xml").read_bytes(), mode=0o644)

    # SELinux precompiled monolithic policy + contexts (skip redundant plat_sepolicy.cil)
    c.add_file("sepolicy", args.sepolicy.read_bytes(), mode=0o644)
    for name in SELINUX_PLAT_KEEP:
        src = sys_dir / "etc" / "selinux" / name
        if src.is_file():
            data = src.read_bytes()
            if name == "plat_property_contexts":
                data += b"\n" + controls
            c.add_file(f"system/etc/selinux/{name}", data, mode=0o644)
    c.add_file(
        "system_ext/etc/selinux/system_ext_file_contexts",
        (args.sys_root / "system_ext/etc/selinux/system_ext_file_contexts").read_bytes(),
        mode=0o644,
    )
    for name in ["vendor_file_contexts", "vendor_property_contexts"]:
        c.add_file(
            f"vendor/etc/selinux/{name}",
            (args.vnd_root / "etc/selinux" / name).read_bytes(),
            mode=0o644,
        )

    raw_cpio = c.encode_newc()
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("wb") as raw_f:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw_f, compresslevel=9, mtime=0) as gz:
            gz.write(raw_cpio)

    gz_size = args.out.stat().st_size
    print(
        f"base-ramdisk: {len(c.entries)} entries, "
        f"sys_libs={len(sys_libs)} (0 missing), "
        f"apex_adbd_libs={len(apex_private_libs)} (0 missing), "
        f"toybox_applets={len(toybox_applets)}, "
        f"raw={len(raw_cpio):,} bytes ({len(raw_cpio)/1024/1024:.2f} MiB), "
        f"gz={gz_size:,} bytes ({gz_size/1024/1024:.2f} MiB)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
