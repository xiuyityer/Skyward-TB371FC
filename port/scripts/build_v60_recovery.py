#!/usr/bin/env python3
"""Build Skyward v60 recovery.img for TB371FC (ACK 6.18.65).

Combines:
  1. Verified Skyward v59 base (deb0b1d60f97c91164135365618826cc6e45bfa281ad3e9072be55f5ebbeeeb6)
  2. Verified ColorOS 17 D21 boot_a.img (e0b86e080946e2f23b061e892d9e820aacd8cc4cbde07ed7370de01ebe814f51):
     - #4 display kernel (Image.gz) + DTB (fixes boot gray-screen)
     - Full /lib/modules/ tree including D21 qcom_pm8150b_charger.ko + D19 tb371fc_smb1396_pps.ko
  3. Matched #4 ABI decryption modules (/skyward/modules/{sg.ko,tb371fc_qseecom_compat.ko})
     and updated /skyward/prepare-vendor.sh SHA-256 pins
  4. Verified isolated fastbootd + libfb_epipe_fix.so + configfs ffs.fastboot rules (clean, no debug spam)
"""
from __future__ import annotations

import gzip
import hashlib
import struct
import subprocess
import zipfile
from collections import deque
from pathlib import Path

BASE_IMG = Path("/Users/xiuyityer/Documents/ChatGPT/Skyward-TB371FC/out/v59/recovery.img")
BASE_SHA = "deb0b1d60f97c91164135365618826cc6e45bfa281ad3e9072be55f5ebbeeeb6"

D21_BOOT = Path("/Users/xiuyityer/Documents/ChatGPT/coloros17 移植/out/phase3-20261227/d21/boot_a.img")
D21_SHA = "e0b86e080946e2f23b061e892d9e820aacd8cc4cbde07ed7370de01ebe814f51"

EDL_ZIP = Path("/Users/xiuyityer/Documents/ChatGPT/coloros17 移植/out/transition498/zui/TB371FC_ZUI_16.0.474_Stock_Restore_EDL.zip")
EDL_ENTRY = "tb371fc-zui-160474-stock-restore/image/recovery.img"

WORK_DIR = Path("/Users/xiuyityer/Documents/ChatGPT/Skyward-TB371FC/out/v60-fastbootd")
SG_K4 = WORK_DIR / "sg_k4.ko"
QSEECOM_K4 = WORK_DIR / "qseecom_k4.ko"
EPIPE_SO = WORK_DIR / "libfb_epipe_fix.so"
SG_K4_SHA = "39ce222c941dc0e0c1f3362f0e899f47e7c6b86ee6bf3edc284f87924b5d5a66"
QSEECOM_K4_SHA = "55fba90350d904f6576bbb963dd7999567b101347353f52437bd847cea9d26bd"

AVBTOOL = Path("/Users/xiuyityer/Documents/Codex/TB371FC-ColorOS14-Port/tools/host-tools/avbtool.py")
OUT_IMG = Path("/Users/xiuyityer/Documents/ChatGPT/Skyward-TB371FC/out/v60/recovery.img")

BIONIC_SKIP = {"libc.so", "libm.so", "libdl.so", "libdl_android.so"}

FASTBOOTD_RC = """\
service fastbootd /system/fastbootd/bin/run-fastbootd.sh
    disabled
    user root
    group system root
    seclabel u:r:recovery:s0
    setenv LD_LIBRARY_PATH /system/fastbootd/lib64:/system/lib64
"""

FASTBOOTD_WRAP = """\
#!/system/bin/sh
export LD_LIBRARY_PATH=/system/fastbootd/lib64:/system/lib64
export LD_PRELOAD=/system/fastbootd/lib64/libfb_epipe_fix.so
exec /system/fastbootd/bin/fastbootd
"""

NEW_USB_RC = """\
# TB371FC ACK 6.18.65 主线 DWC3 UDC 名称为 a600000.usb（非 4.19 原厂 a600000.dwc3）。
# 此片段由 skyward-pack recovery-v2 注入至 system/etc/init/skyward-usb.rc。
# v60: 补齐 fastbootd 所需的 ffs.fastboot configfs 绑定与启停规则，并启用 aio_compat。

on init
    setprop sys.usb.controller "a600000.usb"
    setprop sys.usb.configfs 1
    setprop sys.usb.config_disable 0
    setprop sys.usb.ffs.aio_compat 1
    setprop fastbootd.protocol usb

on early-fs
    mkdir /config 0750 root root
    mount configfs none /config
    mkdir /config/usb_gadget/g1 0770 shell shell
    write /config/usb_gadget/g1/idVendor 0x18d1
    write /config/usb_gadget/g1/idProduct 0x4ee7
    write /config/usb_gadget/g1/bcdDevice 0x0223
    write /config/usb_gadget/g1/bcdUSB 0x0200
    mkdir /config/usb_gadget/g1/strings/0x409 0770 shell shell
    write /config/usb_gadget/g1/strings/0x409/serialnumber ${ro.serialno}
    write /config/usb_gadget/g1/strings/0x409/manufacturer "Lenovo"
    write /config/usb_gadget/g1/strings/0x409/product "TB371FC Skyward Recovery"
    mkdir /config/usb_gadget/g1/configs/b.1 0770 shell shell
    mkdir /config/usb_gadget/g1/configs/b.1/strings/0x409 0770 shell shell
    mkdir /config/usb_gadget/g1/functions/ffs.adb
    mkdir /config/usb_gadget/g1/functions/ffs.fastboot
    mkdir /dev/usb-ffs 0775 shell shell
    mkdir /dev/usb-ffs/adb 0770 shell shell
    mount functionfs adb /dev/usb-ffs/adb rmode=0770,fmode=0660,uid=2000,gid=2000
    mkdir /dev/usb-ffs/fastboot 0770 system system
    mount functionfs fastboot /dev/usb-ffs/fastboot rmode=0770,fmode=0660,uid=1000,gid=1000

on property:sys.usb.config=none && property:sys.usb.configfs=1
    write /config/usb_gadget/g1/UDC "none"
    stop adbd
    stop fastbootd
    setprop sys.usb.ffs.ready 0
    rm /config/usb_gadget/g1/configs/b.1/f1
    setprop sys.usb.state ${sys.usb.config}

on property:sys.usb.config=adb && property:sys.usb.config_disable=0
    start adbd

on property:sys.usb.config=adb && property:sys.usb.ffs.ready=1 && property:sys.usb.configfs=1
    write /config/usb_gadget/g1/idProduct 0x4ee7
    write /config/usb_gadget/g1/configs/b.1/strings/0x409/configuration "adb"
    symlink /config/usb_gadget/g1/functions/ffs.adb /config/usb_gadget/g1/configs/b.1/f1
    write /config/usb_gadget/g1/UDC ${sys.usb.controller}
    setprop sys.usb.state ${sys.usb.config}

on property:sys.usb.config=fastboot && property:sys.usb.config_disable=0
    start fastbootd

on property:sys.usb.config=fastboot && property:sys.usb.ffs.ready=1 && property:sys.usb.configfs=1
    write /config/usb_gadget/g1/idProduct 0x4ee0
    write /config/usb_gadget/g1/configs/b.1/strings/0x409/configuration "fastboot"
    symlink /config/usb_gadget/g1/functions/ffs.fastboot /config/usb_gadget/g1/configs/b.1/f1
    write /config/usb_gadget/g1/UDC ${sys.usb.controller}
    setprop sys.usb.state ${sys.usb.config}
"""


def sha256(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def parse_cpio(rd: bytes) -> list[dict]:
    entries = []
    pos = 0
    while pos + 110 <= len(rd) and rd[pos : pos + 6] == b"070701":
        hdr = [int(rd[pos + 6 + i * 8 : pos + 14 + i * 8], 16) for i in range(13)]
        ino, mode, uid, gid, nlink, mtime, fsize, devmaj, devmin, rdevmaj, rdevmin, nsize, check = hdr
        name = rd[pos + 110 : pos + 110 + nsize - 1].decode("utf-8", "surrogateescape")
        d_start = (pos + 110 + nsize + 3) & ~3
        data = rd[d_start : d_start + fsize]
        pos = (d_start + fsize + 3) & ~3
        if name == "TRAILER!!!":
            break
        entries.append(
            dict(
                name=name, ino=ino, mode=mode, uid=uid, gid=gid, nlink=nlink,
                mtime=mtime, data=data, devmaj=devmaj, devmin=devmin,
                rdevmaj=rdevmaj, rdevmin=rdevmin,
            )
        )
    return entries


def build_cpio(entries: list[dict]) -> bytes:
    out = bytearray()
    for idx, e in enumerate(entries, 1):
        name_b = e["name"].encode("utf-8", "surrogateescape") + b"\x00"
        data = e["data"]
        hdr = (
            f"070701"
            f"{idx:08x}{e['mode']:08x}{e['uid']:08x}{e['gid']:08x}"
            f"{e['nlink']:08x}{e['mtime']:08x}{len(data):08x}"
            f"{e['devmaj']:08x}{e['devmin']:08x}{e['rdevmaj']:08x}{e['rdevmin']:08x}"
            f"{len(name_b):08x}{0:08x}"
        ).encode("ascii")
        out += hdr + name_b
        if len(out) & 3:
            out += b"\x00" * (4 - (len(out) & 3))
        out += data
        if len(out) & 3:
            out += b"\x00" * (4 - (len(out) & 3))
    trailer = b"070701" + b"0" * 8 * 11 + f"{len('TRAILER!!!') + 1:08x}".encode("ascii") + b"0" * 8 + b"TRAILER!!!\x00"
    out += trailer
    if len(out) & 3:
        out += b"\x00" * (4 - (len(out) & 3))
    return bytes(out)


def dt_needed(elf_bytes: bytes) -> list[str]:
    if elf_bytes[:4] != b"\x7fELF":
        return []
    e_shoff = struct.unpack_from("<Q", elf_bytes, 40)[0]
    e_shentsize, e_shnum, _ = struct.unpack_from("<HHH", elf_bytes, 58)
    dyn_off = dyn_sz = dynstr_off = dynstr_sz = 0
    for i in range(e_shnum):
        sh = e_shoff + i * e_shentsize
        _, sh_type, _, _, sh_offset, sh_size, sh_link = struct.unpack_from("<IIQQQQI", elf_bytes, sh)
        if sh_type == 6:
            dyn_off, dyn_sz = sh_offset, sh_size
            str_sh = e_shoff + sh_link * e_shentsize
            _, _, _, _, dynstr_off, dynstr_sz = struct.unpack_from("<IIQQQQ", elf_bytes, str_sh)
            break
    if not dyn_off:
        return []
    strtab = elf_bytes[dynstr_off : dynstr_off + dynstr_sz]
    deps = []
    for o in range(dyn_off, dyn_off + dyn_sz, 16):
        tag, val = struct.unpack_from("<qQ", elf_bytes, o)
        if tag == 0:
            break
        if tag == 1:
            end = strtab.find(b"\x00", val)
            deps.append(strtab[val:end].decode())
    return deps


def unpack_boot_v2(img: bytes) -> dict:
    assert img[:8] == b"ANDROID!", "Not an Android boot image"
    ksize, kaddr, rsize, raddr, ssize, saddr, taddr, psize, hdr_ver = struct.unpack_from("<9I", img, 8)
    assert hdr_ver == 2, f"Expected boot header v2, got v{hdr_ver}"
    rec_dtbo_size, rec_dtbo_off, hdr_size, dtb_size, dtb_addr = struct.unpack_from("<IQIIQ", img, 1632)

    def align(n: int) -> int:
        return ((n + psize - 1) // psize) * psize

    off = psize
    kernel = img[off : off + ksize]; off += align(ksize)
    ramdisk = img[off : off + rsize]; off += align(rsize)
    second = img[off : off + ssize]; off += align(ssize)
    rec_dtbo = img[off : off + rec_dtbo_size]; off += align(rec_dtbo_size)
    dtb = img[off : off + dtb_size]
    return dict(
        hdr=bytearray(img[:psize]), psize=psize, kernel=kernel, ramdisk=ramdisk,
        second=second, rec_dtbo=rec_dtbo, dtb=dtb, total_size=len(img),
    )


def pack_boot_v2(hdr_tpl: bytes, psize: int, kernel: bytes, ramdisk: bytes, second: bytes, rec_dtbo: bytes, dtb: bytes) -> bytes:
    def align(n: int) -> int:
        return ((n + psize - 1) // psize) * psize

    def pad(b: bytes) -> bytes:
        rem = align(len(b)) - len(b)
        return b + b"\x00" * rem

    hdr = bytearray(hdr_tpl)
    struct.pack_into("<I", hdr, 8, len(kernel))
    struct.pack_into("<I", hdr, 16, len(ramdisk))
    struct.pack_into("<I", hdr, 24, len(second))
    struct.pack_into("<I", hdr, 1632, len(rec_dtbo))
    if rec_dtbo:
        dtbo_off = psize + align(len(kernel)) + align(len(ramdisk)) + align(len(second))
        struct.pack_into("<Q", hdr, 1636, dtbo_off)
    struct.pack_into("<I", hdr, 1648, len(dtb))

    h = hashlib.sha1()
    for blob in (kernel, ramdisk, second, rec_dtbo, dtb):
        if blob or blob is kernel or blob is ramdisk or blob is second:
            h.update(blob)
            h.update(struct.pack("<I", len(blob)))
    hdr[576:596] = h.digest()
    hdr[596:608] = b"\x00" * 12

    out = bytearray()
    out += bytes(hdr)
    out += pad(kernel)
    out += pad(ramdisk)
    if second:
        out += pad(second)
    if rec_dtbo:
        out += pad(rec_dtbo)
    if dtb:
        out += pad(dtb)
    return bytes(out)


def make_entry(name: str, mode: int, data: bytes = b"", uid: int = 0, gid: int = 0) -> dict:
    is_dir = (mode & 0o170000) == 0o040000
    return dict(
        name=name, ino=0, mode=mode, uid=uid, gid=gid,
        nlink=2 if is_dir else 1, mtime=0, data=data,
        devmaj=0, devmin=0, rdevmaj=0, rdevmin=0,
    )


def main():
    base_bytes = BASE_IMG.read_bytes()
    assert sha256(base_bytes) == BASE_SHA, "Base v59 SHA mismatch"
    v59_parts = unpack_boot_v2(base_bytes)
    v59_entries = parse_cpio(gzip.decompress(v59_parts["ramdisk"]))

    d21_bytes = D21_BOOT.read_bytes()
    assert sha256(d21_bytes) == D21_SHA, "D21 boot_a SHA mismatch"
    d21_parts = unpack_boot_v2(d21_bytes)
    d21_entries = parse_cpio(gzip.decompress(d21_parts["ramdisk"]))
    d21_mods = [e for e in d21_entries if e["name"] == "lib/modules" or e["name"].startswith("lib/modules/")]

    sg_bytes = SG_K4.read_bytes()
    qs_bytes = QSEECOM_K4.read_bytes()
    assert sha256(sg_bytes) == SG_K4_SHA, "sg_k4.ko SHA mismatch"
    assert sha256(qs_bytes) == QSEECOM_K4_SHA, "qseecom_k4.ko SHA mismatch"

    # 1. Replace entire lib/modules/ tree with D21 #4 modules
    kept = [e for e in v59_entries if not (e["name"] == "lib/modules" or e["name"].startswith("lib/modules/"))]
    kept.extend(d21_mods)
    v_map = {e["name"]: e for e in kept}

    # 2. Update skyward/modules/{sg.ko, tb371fc_qseecom_compat.ko} + prepare-vendor.sh pins
    v_map["skyward/modules/sg.ko"]["data"] = sg_bytes
    v_map["skyward/modules/tb371fc_qseecom_compat.ko"]["data"] = qs_bytes
    pv = v_map["skyward/prepare-vendor.sh"]["data"].decode()
    assert "818f9686f26db24d1c93451a6fdd66c95e0ac4de39e7bad45bf85a67ddc7a158" in pv
    assert "26b563b3a433f4a1a1ed00215a48f1cb4374e870b2cda0b086a11028d744d14a" in pv
    pv = pv.replace("818f9686f26db24d1c93451a6fdd66c95e0ac4de39e7bad45bf85a67ddc7a158", QSEECOM_K4_SHA)
    pv = pv.replace("26b563b3a433f4a1a1ed00215a48f1cb4374e870b2cda0b086a11028d744d14a", SG_K4_SHA)
    v_map["skyward/prepare-vendor.sh"]["data"] = pv.encode()

    # 3. Extract stock fastbootd + isolated libs
    with zipfile.ZipFile(EDL_ZIP) as z:
        stock_img = z.read(EDL_ENTRY)
    stock_parts = unpack_boot_v2(stock_img)
    stock_entries = parse_cpio(gzip.decompress(stock_parts["ramdisk"]))
    stock_map = {e["name"]: e for e in stock_entries}
    stock_libs = {k.split("/")[-1]: k for k in stock_map if k.startswith("system/lib64/")}

    roots = ["system/bin/fastbootd", "system/lib64/hw/android.hardware.fastboot@1.0-impl-mock.so"]
    q = deque(roots)
    seen = set(roots)
    libs_to_copy = []
    while q:
        cur = q.popleft()
        for dep in dt_needed(stock_map[cur]["data"]):
            if dep in BIONIC_SKIP:
                assert f"system/lib64/{dep}" in v_map, f"Missing bionic {dep}"
                continue
            src = stock_libs.get(dep)
            assert src is not None, f"Unresolved DT_NEEDED: {dep}"
            if src not in seen:
                seen.add(src)
                libs_to_copy.append((dep, src))
                q.append(src)

    # 4. Update ld.config.txt & skyward-usb.rc
    ld_cfg = v_map["skyward/ld.config.txt"]["data"].decode()
    ld_cfg = ld_cfg.replace(
        "dir.adbd = /system/adbd/bin\n",
        "dir.adbd = /system/adbd/bin\ndir.fastbootd = /system/fastbootd/bin\n",
        1,
    ) + (
        "\n[fastbootd]\n"
        "namespace.default.isolated = false\n"
        "namespace.default.search.paths = /system/fastbootd/lib64:/system/lib64\n"
    )
    v_map["skyward/ld.config.txt"]["data"] = ld_cfg.encode()
    v_map["system/etc/init/skyward-usb.rc"]["data"] = NEW_USB_RC.encode()

    additions = [
        make_entry("dev/usb-ffs/fastboot", 0o040770, uid=1000, gid=1000),
        make_entry("system/fastbootd", 0o040755),
        make_entry("system/fastbootd/bin", 0o040755),
        make_entry("system/fastbootd/lib64", 0o040755),
        make_entry("system/fastbootd/lib64/hw", 0o040755),
        make_entry("system/fastbootd/bin/fastbootd", 0o100755, stock_map["system/bin/fastbootd"]["data"]),
        make_entry("system/fastbootd/bin/run-fastbootd.sh", 0o100755, FASTBOOTD_WRAP.encode()),
        make_entry("system/fastbootd/lib64/libfb_epipe_fix.so", 0o100644, EPIPE_SO.read_bytes()),
        make_entry(
            "system/fastbootd/lib64/hw/android.hardware.fastboot@1.0-impl-mock.so",
            0o100644,
            stock_map["system/lib64/hw/android.hardware.fastboot@1.0-impl-mock.so"]["data"],
        ),
        make_entry("system/lib64/hw", 0o040755),
        make_entry(
            "system/lib64/hw/android.hardware.fastboot@1.0-impl-mock.so",
            0o100644,
            stock_map["system/lib64/hw/android.hardware.fastboot@1.0-impl-mock.so"]["data"],
        ),
        make_entry("system/etc/init/fastbootd.rc", 0o100644, FASTBOOTD_RC.encode()),
    ]
    for dep, src in sorted(libs_to_copy):
        additions.append(make_entry(f"system/fastbootd/lib64/{dep}", 0o100644, stock_map[src]["data"]))

    for a in additions:
        assert a["name"] not in v_map, f"Duplicate entry {a['name']}"
        kept.append(a)

    new_cpio = build_cpio(kept)
    new_rd_gz = gzip.compress(new_cpio, compresslevel=6, mtime=0)
    raw_img = pack_boot_v2(
        v59_parts["hdr"], v59_parts["psize"],
        d21_parts["kernel"], new_rd_gz, v59_parts["second"], v59_parts["rec_dtbo"], d21_parts["dtb"],
    )

    OUT_IMG.parent.mkdir(parents=True, exist_ok=True)
    OUT_IMG.write_bytes(raw_img)
    subprocess.run(
        [
            "python3", str(AVBTOOL), "add_hash_footer",
            "--image", str(OUT_IMG),
            "--partition_name", "recovery",
            "--partition_size", "104857600",
        ],
        check=True,
    )
    final_bytes = OUT_IMG.read_bytes()
    assert len(final_bytes) == 104857600 and final_bytes[-64:-60] == b"AVBf"
    print(f"Kernel: D21 #4 ({len(d21_parts['kernel'])} B, sha256={sha256(d21_parts['kernel'])[:16]})")
    print(f"DTB:    D21 #4 ({len(d21_parts['dtb'])} B, sha256={sha256(d21_parts['dtb'])[:16]})")
    print(f"Modules replaced: {len(d21_mods)} entries + sg_k4 + qseecom_k4")
    print(f"Ramdisk gz: {len(new_rd_gz)} B")
    print(f"Output: {OUT_IMG} ({len(final_bytes)} B)")
    print(f"SHA256: {sha256(final_bytes)}")


if __name__ == "__main__":
    main()
