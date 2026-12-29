#!/usr/bin/env python3
"""Build Skyward v61 recovery.img & release ZIP for TB371FC (ACK 6.18.65).

Based on verified Skyward v60 recovery.img (#4 no-gray-screen kernel + DTB,
matched #4 decryption modules, isolated fastbootd + libfb_epipe_fix.so) and
updates lib/modules/pm8150b/qcom_pm8150b_charger.ko to DEVICE_VERIFIED D25
(fixes 33W PPS / OnePlus QC3.0 / 18W QC3.0 three-charger rotation and
TYPEC_MISC_STATUS BIT(7) false-positive blocking QC negotiation).
"""
from __future__ import annotations

import gzip
import hashlib
import struct
import subprocess
import zipfile
from pathlib import Path

ROOT = Path("/Users/xiuyityer/Documents/ChatGPT/Skyward-TB371FC")
V60_IMG = ROOT / "out/v60/recovery.img"
D25_KO = Path("/Users/xiuyityer/Documents/ChatGPT/coloros17 移植/out/phase3-20261227/d25/qcom_pm8150b_charger.ko")
D25_KO_SHA = "58c6d903d204ac9c4fc53b5b442757dbdf36e0ca622a09e42bf3de18070df313"
AVBTOOL = Path("/Users/xiuyityer/Documents/Codex/TB371FC-ColorOS14-Port/tools/host-tools/avbtool.py")

OUT_IMG = ROOT / "out/v61/recovery.img"
REL_DIR = ROOT / "out/release-61"
IMG_ENTRY = "skyward-v0.6.1+tb371fc.61-tb371fc-coloros17-6.18.65.img"
ZIP_PATH = REL_DIR / "skyward-v0.6.1+tb371fc.61-tb371fc-coloros17-6.18.65.zip"
PART_SIZE = 104857600


def sha256(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def align(n: int, a: int) -> int:
    return (n + a - 1) & ~(a - 1)


def parse_cpio(rd: bytes) -> list[dict]:
    entries = []
    pos = 0
    while pos + 110 <= len(rd) and rd[pos : pos + 6] == b"070701":
        hdr = [int(rd[pos + 6 + i * 8 : pos + 14 + i * 8], 16) for i in range(13)]
        ino, mode, uid, gid, nlink, mtime, fsize, devmaj, devmin, rdevmaj, rdevmin, nsize, _ = hdr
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
        out.extend(hdr)
        out.extend(name_b)
        while len(out) % 4:
            out.append(0)
        out.extend(data)
        while len(out) % 4:
            out.append(0)
    trailer = b"TRAILER!!!\x00"
    out.extend(
        (
            f"0707010000000000000000000000000000000000000001000000000000000000"
            f"00000000000000000000000000000000{len(trailer):08x}00000000"
        ).encode("ascii")
    )
    out.extend(trailer)
    while len(out) % 4:
        out.append(0)
    return bytes(out)


def unpack_boot_v2(img: bytes) -> dict:
    assert img[:8] == b"ANDROID!", "Bad boot magic"
    k_sz, _, r_sz, _, s_sz, _, _, pg, ver = struct.unpack_from("<9I", img, 8)
    assert ver == 2, f"Expected boot header v2, got {ver}"
    rd_sz = struct.unpack_from("<I", img, 1632)[0]
    dtb_sz = struct.unpack_from("<I", img, 1648)[0]

    k_off = pg
    r_off = k_off + align(k_sz, pg)
    s_off = r_off + align(r_sz, pg)
    rd_off = s_off + align(s_sz, pg)
    dtb_off = rd_off + align(rd_sz, pg)
    return dict(
        hdr=bytearray(img[:pg]),
        psize=pg,
        kernel=img[k_off : k_off + k_sz],
        ramdisk=img[r_off : r_off + r_sz],
        second=img[s_off : s_off + s_sz],
        rec_dtbo=img[rd_off : rd_off + rd_sz],
        dtb=img[dtb_off : dtb_off + dtb_sz],
    )


def pack_boot_v2(hdr: bytearray, pg: int, kernel: bytes, ramdisk: bytes,
                 second: bytes, rec_dtbo: bytes, dtb: bytes) -> bytes:
    struct.pack_into("<I", hdr, 8, len(kernel))
    struct.pack_into("<I", hdr, 16, len(ramdisk))
    struct.pack_into("<I", hdr, 24, len(second))
    struct.pack_into("<I", hdr, 1632, len(rec_dtbo))
    struct.pack_into("<I", hdr, 1648, len(dtb))
    out = bytearray(hdr)
    for part in (kernel, ramdisk, second, rec_dtbo, dtb):
        if part:
            out.extend(part)
            rem = len(part) % pg
            if rem:
                out.extend(b"\x00" * (pg - rem))
    return bytes(out)


def main() -> None:
    v60_bytes = V60_IMG.read_bytes()
    d25_bytes = D25_KO.read_bytes()
    assert sha256(d25_bytes) == D25_KO_SHA, f"Unexpected D25 ko sha256: {sha256(d25_bytes)}"

    parts = unpack_boot_v2(v60_bytes)
    entries = parse_cpio(gzip.decompress(parts["ramdisk"]))
    replaced = 0
    for e in entries:
        if e["name"] == "lib/modules/pm8150b/qcom_pm8150b_charger.ko":
            old_sha = sha256(e["data"])
            e["data"] = d25_bytes
            replaced += 1
            print(f"Replaced {e['name']}: {old_sha[:16]} -> {D25_KO_SHA[:16]}")
    assert replaced == 1, f"Expected 1 replacement, got {replaced}"

    new_rd_gz = gzip.compress(build_cpio(entries), compresslevel=6, mtime=0)
    raw_img = pack_boot_v2(
        parts["hdr"], parts["psize"],
        parts["kernel"], new_rd_gz, parts["second"], parts["rec_dtbo"], parts["dtb"],
    )

    OUT_IMG.parent.mkdir(parents=True, exist_ok=True)
    OUT_IMG.write_bytes(raw_img)
    subprocess.run(
        [
            "python3", str(AVBTOOL), "add_hash_footer",
            "--image", str(OUT_IMG),
            "--partition_name", "recovery",
            "--partition_size", str(PART_SIZE),
        ],
        check=True,
    )

    final_bytes = OUT_IMG.read_bytes()
    assert len(final_bytes) == PART_SIZE and final_bytes[-64:-60] == b"AVBf"
    # Readback verify replaced module inside final AVB-signed image
    rb_parts = unpack_boot_v2(final_bytes)
    rb_entries = parse_cpio(gzip.decompress(rb_parts["ramdisk"]))
    rb_map = {e["name"]: e["data"] for e in rb_entries}
    assert sha256(rb_map["lib/modules/pm8150b/qcom_pm8150b_charger.ko"]) == D25_KO_SHA

    REL_DIR.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(ZIP_PATH, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
        zf.write(OUT_IMG, arcname=IMG_ENTRY)

    zip_sha = sha256(ZIP_PATH.read_bytes())
    (REL_DIR / "SHA256SUMS").write_text(f"{zip_sha}  {ZIP_PATH.name}\n", encoding="utf-8")

    print(f"recovery.img: {OUT_IMG} ({len(final_bytes)} B, sha256={sha256(final_bytes)})")
    print(f"release zip:  {ZIP_PATH} ({ZIP_PATH.stat().st_size} B, sha256={zip_sha})")
    print("Readback verify: PASS")


if __name__ == "__main__":
    main()
