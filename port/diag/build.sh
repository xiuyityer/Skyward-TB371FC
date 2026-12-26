#!/bin/bash
# Run from the Skyward adapter directory with prepared C17 inputs and release binaries.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 tests/check-init.py
d=out/diag-v59
mkdir -p "$d"
src=$(cd .. && pwd)
echo '625371f1cedd649ccbeeda47b7e317a8ddb5554dafda553c20808355b2413efa  inputs/boot_a_qc13_dsi3.img' | sha256sum -c -
sha256sum -c charger-v7.sha256
# Never attach the old serial log gadget after the USB defaults were reset.
cp init/init-stage0.sh "$d/stage0.sh"
sh -n "$d/stage0.sh"
cp init/init.rc "$d/init.rc"
test -s out/skyward-recovery.sepolicy
cp init/skyward-usb.rc "$d/usb.rc"
python3 scripts/build-base-ramdisk.py --sys-root c17-base/sys --vnd-root c17-base/vnd \
    --charger inputs/qcom_pm8150b_charger_v25.ko \
    --adbd-root c17-adbd/extract --extra-root c17-extra --sepolicy out/skyward-recovery.sepolicy \
    --init-rc "$d/init.rc" --prop-default init/prop.default --skyward-bin "$src"/target/aarch64-linux-android/release/skyward \
    --readelf readelf --out "$d/base.gz"
f="$src"/resources/fonts
out/skyward-pack-host recovery-v2 --kernel-boot inputs/boot_a_qc13_dsi3.img \
    --base-ramdisk "$d/base.gz" --stage0-init "$d/stage0.sh" --usb-rc "$d/usb.rc" \
    --binary "$src"/target/aarch64-linux-android/release/skyward --system-init out/system-init --config devices/tb371fc.toml \
    --font "$f/MiSansVF.ttf" --mono "$f/KirkMono-Regular.ttf" --mono-license "$f/KirkMono-OFL.txt" \
    --inherit-prefix lib/modules --inherit-prefix lib/firmware --inherit-prefix bin/busybox \
    --inherit-prefix fstab.tb371fc --inherit-prefix first_stage_init \
    --partition-size 104857600 --out "$d/recovery.img"
python3 tests/check-image.py --diagnostic "$d/recovery.img"
sha256sum "$d"/*.{img,gz,rc,sh} "$src"/target/aarch64-linux-android/release/skyward out/{skyward-pack-host,system-init,skyward-recovery.sepolicy} inputs/boot_a_qc13_dsi3.img > "$d/SHA256SUMS"
cat charger-v7.sha256 >> "$d/SHA256SUMS"
cat "$d/SHA256SUMS"
