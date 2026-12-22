#!/usr/bin/env python3
"""Read-only inspector for TB371FC ACK 6.18.65 boot header v2 images.

Prints a sanitized JSON profile (header geometry, section sizes/SHA-256,
ramdisk format, kernel module list) without modifying the input image.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import pathlib
import struct
import sys


def align_up(value: int, page: int) -> int:
    return ((value + page - 1) // page) * page


def parse_cpio_names(raw: bytes) -> list[str]:
    names: list[str] = []
    pos = 0
    while pos + 110 <= len(raw) and raw[pos : pos + 6] == b"070701":
        namesize = int(raw[pos + 94 : pos + 102], 16)
        filesize = int(raw[pos + 54 : pos + 62], 16)
        name = raw[pos + 110 : pos + 110 + namesize - 1].decode("utf-8", errors="replace")
        if name == "TRAILER!!!":
            break
        names.append(name)
        data_pos = (pos + 110 + namesize + 3) & ~3
        pos = (data_pos + filesize + 3) & ~3
    return names


def inspect_boot_v2(path: pathlib.Path) -> dict:
    data = path.read_bytes()
    if data[:8] != b"ANDROID!":
        raise SystemExit(f"{path}: missing ANDROID! magic")
    (
        kernel_size,
        kernel_addr,
        ramdisk_size,
        ramdisk_addr,
        second_size,
        second_addr,
        tags_addr,
        page_size,
        header_version,
        os_version,
    ) = struct.unpack_from("<10I", data, 8)
    if header_version not in (0, 1, 2):
        raise SystemExit(f"{path}: expected header v0-v2, got v{header_version}")

    cmdline_p1 = data[64:576]
    cmdline_p2 = data[608:1632]
    cmdline = (cmdline_p1 + cmdline_p2).split(b"\x00", 1)[0].decode("utf-8", errors="replace")

    rec_dtbo_size = 0
    dtb_size = 0
    dtb_addr = 0
    if header_version >= 1:
        rec_dtbo_size = struct.unpack_from("<I", data, 1632)[0]
    if header_version == 2:
        dtb_size = struct.unpack_from("<I", data, 1648)[0]
        dtb_addr = struct.unpack_from("<Q", data, 1652)[0]

    k_off = page_size
    r_off = k_off + align_up(kernel_size, page_size)
    s_off = r_off + align_up(ramdisk_size, page_size)
    rdtbo_off = s_off + align_up(second_size, page_size)
    dtb_off = rdtbo_off + align_up(rec_dtbo_size, page_size)

    kernel = data[k_off : k_off + kernel_size]
    ramdisk = data[r_off : r_off + ramdisk_size]
    dtb = data[dtb_off : dtb_off + dtb_size]

    if ramdisk.startswith(b"\x1f\x8b"):
        rd_format = "gzip"
        cpio = gzip.decompress(ramdisk)
    elif ramdisk.startswith(b"\x02\x21\x4c\x18"):
        rd_format = "lz4-legacy"
        cpio = b""
    elif ramdisk.startswith(b"070701"):
        rd_format = "cpio-newc"
        cpio = ramdisk
    else:
        rd_format = "unknown"
        cpio = b""

    names = parse_cpio_names(cpio) if cpio else []
    modules = sorted(n for n in names if n.endswith(".ko"))
    required = [
        "lib/modules/tb371fc-ktz8866.ko",
        "lib/modules/panel-novatek-nt36523.ko",
        "lib/modules/nt36523_ts.ko",
        "lib/modules/mm8013.ko",
        "lib/modules/rtc-pm8xxx.ko",
        "lib/modules/wlan/ath11k_pci.ko",
        "lib/modules/pm8150b/qcom_pm8150b_charger.ko",
        "lib/modules/pm8150b/ps5169.ko",
        "bin/busybox",
        "fstab.tb371fc",
    ]
    missing = [r for r in required if r not in names] if names else required

    return {
        "image_size": len(data),
        "image_sha256": hashlib.sha256(data).hexdigest(),
        "header_version": header_version,
        "page_size": page_size,
        "kernel_addr": hex(kernel_addr),
        "ramdisk_addr": hex(ramdisk_addr),
        "second_addr": hex(second_addr),
        "tags_addr": hex(tags_addr),
        "dtb_addr": hex(dtb_addr),
        "os_version": hex(os_version),
        "kernel_size": kernel_size,
        "kernel_sha256": hashlib.sha256(kernel).hexdigest(),
        "ramdisk_size": ramdisk_size,
        "ramdisk_format": rd_format,
        "ramdisk_sha256": hashlib.sha256(ramdisk).hexdigest(),
        "dtb_size": dtb_size,
        "dtb_sha256": hashlib.sha256(dtb).hexdigest() if dtb else None,
        "cmdline": cmdline,
        "entry_count": len(names),
        "module_count": len(modules),
        "missing_required_entries": missing,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("boot_img", type=pathlib.Path, help="Path to TB371FC 6.18 boot_a.img")
    parser.add_argument("--out", type=pathlib.Path, help="Optional JSON output path")
    args = parser.parse_args()
    profile = inspect_boot_v2(args.boot_img)
    text = json.dumps(profile, indent=2, ensure_ascii=False) + "\n"
    if args.out:
        args.out.write_text(text, encoding="utf-8")
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
