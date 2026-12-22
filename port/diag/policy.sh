#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
cil=c17-cil
mkdir -p out
if grep -Eq '^[[:space:]]*\(typepermissive' "$cil"/{plat_sepolicy,system_ext_sepolicy,product_sepolicy,vendor_sepolicy}.cil; then
    echo "Refusing a permissive domain" >&2
    exit 1
fi
if grep -Eq '^[[:space:]]*\(typepermissive' sepolicy/skyward-recovery.cil && [[ ${DIAGNOSTIC:-0} != 1 ]]; then
    echo "Recovery policy still requires diagnostic mode" >&2
    exit 1
fi
secilc -m -M true -G -c 33 -o out/skyward-recovery.sepolicy -f /dev/null \
    "$cil"/{plat_sepolicy,system_ext_sepolicy,product_sepolicy,plat_pub_versioned,30.0,30.0.compat,vendor_sepolicy}.cil \
    sepolicy/skyward-recovery.cil
