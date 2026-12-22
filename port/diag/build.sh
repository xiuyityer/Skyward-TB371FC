#!/bin/bash
# Run from the Skyward adapter directory with prepared C17 inputs and release binaries.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 tests/check-init.py
d=out/diag-v22
mkdir -p "$d"
src=$(cd .. && pwd)
echo '3a30624c8acec881b6d09cc37a62eb8635f76e26c089c5d599791fff75eeefb4  inputs/boot_a_qc13_dsi3_perm.img' | sha256sum -c -
sed '/^# 8\./r diag/observe.sh' init/init-stage0.sh > "$d/stage0.sh"
grep -q Skyward-V22 "$d/stage0.sh"
sh -n "$d/stage0.sh"
sed -e '/^on early-init/a\    loglevel 7' \
    -e '/^    start ueventd/a\    write /dev/kmsg "<10>V22 requested ueventd"' \
    -e '/^on init$/a\    write /dev/kmsg "<10>V22 init"' \
    -e '/^on boot$/a\    write /dev/kmsg "<10>V22 boot"' \
    -e '/^service /a\    stdio_to_kmsg' \
    init/init.rc > "$d/init.rc"
cp init/skyward-usb.rc "$d/usb.rc"
python3 scripts/build-base-ramdisk.py --sys-root c17-base/sys --vnd-root c17-base/vnd \
    --adbd-root c17-adbd/extract --extra-root c17-extra --sepolicy c17-base/pol/skyward-recovery.sepolicy \
    --init-rc "$d/init.rc" --prop-default init/prop.default --skyward-bin "$src"/target/aarch64-linux-android/release/skyward \
    --readelf readelf --out "$d/base.gz"
f="$src"/resources/fonts
out/skyward-pack-host recovery-v2 --kernel-boot inputs/boot_a_qc13_dsi3_perm.img \
    --base-ramdisk "$d/base.gz" --stage0-init "$d/stage0.sh" --usb-rc "$d/usb.rc" \
    --binary "$src"/target/aarch64-linux-android/release/skyward --system-init out/system-init --config devices/tb371fc.toml \
    --font "$f/MiSansVF.ttf" --mono "$f/KirkMono-Regular.ttf" --mono-license "$f/KirkMono-OFL.txt" \
    --inherit-prefix lib/modules --inherit-prefix lib/firmware --inherit-prefix bin/busybox \
    --inherit-prefix fstab.tb371fc --inherit-prefix first_stage_init \
    --partition-size 104857600 --out "$d/recovery.img"
sha256sum "$d"/*.{img,gz,rc,sh} "$src"/target/aarch64-linux-android/release/skyward out/{skyward-pack-host,system-init} > "$d/SHA256SUMS"
cat "$d/SHA256SUMS"
