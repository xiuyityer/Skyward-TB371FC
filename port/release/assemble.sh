#!/bin/bash
# Local builds only. This script never flashes a device or uploads an artifact.
set -euo pipefail
cd "$(dirname "$0")/../.."
sha256sum -c --quiet SHA256SUMS
mode=${1:-release}
case "$mode" in
    release) export DIAGNOSTIC=0 ;;
    diagnostic) export DIAGNOSTIC=1 ;;
    *) echo "Usage: bash port/release/assemble.sh [release|diagnostic]" >&2; exit 2 ;;
esac
sha256sum -c <<'SHA'
625371f1cedd649ccbeeda47b7e317a8ddb5554dafda553c20808355b2413efa  port/inputs/boot_a_qc13_dsi3.img
91f87957434d381a03f52c5d8348f22ba676ca6232730b5a106387ba75b18264  resources/fonts/KirkMono-Regular.ttf
0ddef90648998900175cfdca9a6f087a2544c182f130b0ad4f7e94a03a115e79  resources/fonts/MiSansVF.ttf
SHA
(cd port && sha256sum -c charger-v7.sha256)
bash port/diag/policy.sh
python3 port/tests/check-init.py
export CARGO_TARGET_DIR="$PWD/target"
cargo ndk -t arm64-v8a --platform 30 build --locked --release -p skyward
RUSTFLAGS="-C target-feature=+crt-static" cargo ndk -t arm64-v8a --platform 30 build --locked --release -p skyward-system-init --target-dir target/system-init
cargo build --locked -p skyward-pack
install -m 755 target/debug/skyward-pack port/out/skyward-pack-host
install -m 755 target/system-init/aarch64-linux-android/release/system-init port/out/system-init
bash port/diag/build.sh
if [[ "$mode" == release ]]; then
    python3 port/tests/check-image.py port/out/diag-v59/recovery.img
fi
