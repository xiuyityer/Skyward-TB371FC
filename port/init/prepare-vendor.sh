#!/bin/busybox sh
# Called after Skyward has mounted this slot's vendor image, before vendor services.
set -eu
bb=/bin/busybox
[ "$("$bb" uname -r)" = 6.18.65-tb371fc-coloros17 ]
"$bb" grep -q ' /vendor erofs ro,' /proc/mounts
[ -b /dev/block/by-name/ssd ]
cd /vendor/lib/modules
"$bb" sha256sum -c - <<'CHECK'
818f9686f26db24d1c93451a6fdd66c95e0ac4de39e7bad45bf85a67ddc7a158  tb371fc_qseecom_compat.ko
26b563b3a433f4a1a1ed00215a48f1cb4374e870b2cda0b086a11028d744d14a  sg.ko
CHECK
for module in tb371fc_qseecom_compat sg; do
    [ -d "/sys/module/$module" ] || "$bb" insmod "$module.ko"
done
for node in /dev/qseecom /dev/sg0 /dev/sg3; do
    count=0
    while [ ! -c "$node" ]; do
        [ "$count" -lt 30 ] || exit 1
        "$bb" sleep 0.1
        count=$((count + 1))
    done
done
# Mirror the C17 UFS alias in /dev only. Do not replace existing device links.
alias_dir=/dev/block/tb371fc-ufshc
"$bb" mkdir -p "$alias_dir/by-name"
ensure_link() {
    if [ -L "$2" ]; then
        [ "$("$bb" readlink "$2")" = "$1" ]
    else
        [ ! -e "$2" ] && "$bb" ln -s "$1" "$2"
    fi
}
ensure_link /dev/block/by-name/ssd "$alias_dir/by-name/ssd"
ensure_link "$alias_dir" /dev/block/bootdevice

# The installed service names its older C++ runtime by absolute path. Use
# recovery's matching liblog/libc++ pair without writing to the vendor image.
dest=/vendor/lib64/tb371fc-soft-security/libc++.so
if [ -f "$dest" ]; then
    [ ! -L "$dest" ] || exit 1
    if ! "$bb" grep -Fq " $dest " /proc/mounts; then
        "$bb" mount -o bind /system/lib64/libc++.so "$dest"
    fi
    "$bb" mount -o remount,bind,ro "$dest"
    "$bb" grep -Fq " $dest rootfs ro," /proc/mounts
fi

# init-launched vendor processes can lose LD_LIBRARY_PATH on transition.
# Use the installed vendor ABI for vendor programs only, keeping the
# framework and recovery on their own runtime.
[ -d /linkerconfig ]
[ ! -e /linkerconfig/ld.config.txt ]
"$bb" cat >/linkerconfig/ld.config.txt <<'CONFIG'
dir.vendor = /vendor/bin/hw
dir.system = /system/bin
dir.system = /system_ext/bin

[vendor]
namespace.default.isolated = false
namespace.default.search.paths = /skyward/wlan-lib:/vendor/lib64:/apex/com.android.vndk.v30/lib64:/system/lib64:/system_ext/lib64:/mnt/system/system/lib64:/apex/com.android.i18n/lib64

[system]
namespace.default.isolated = false
namespace.default.search.paths = /system/lib64:/system_ext/lib64:/vendor/lib64
CONFIG
