# Keep Android in control of USB. Only collect a snapshot if binding fails.
(
    "$bb" sleep 20
    state=$(/system/bin/getprop sys.usb.config 2>/dev/null)
    [ "$state" != none ] || exit 0
    [ -z "$("$bb" cat /config/usb_gadget/g1/UDC 2>/dev/null)" ] || exit 0
    "$bb" mount -t configfs configfs /config 2>/dev/null || true
    g=/config/usb_gadget/gdiag
    "$bb" mkdir -p "$g/strings/0x409" "$g/configs/b.1/strings/0x409" "$g/functions/acm.GS0"
    echo 0x1d6b > "$g/idVendor"
    echo 0x0104 > "$g/idProduct"
    echo TB371FC-DIAG > "$g/strings/0x409/serialnumber"
    echo Lenovo > "$g/strings/0x409/manufacturer"
    echo Skyward-V22 > "$g/strings/0x409/product"
    echo acm > "$g/configs/b.1/strings/0x409/configuration"
    "$bb" ln -s "$g/functions/acm.GS0" "$g/configs/b.1/f1"
    echo a600000.usb > "$g/UDC" || exit 0
    "$bb" sleep 3
    "$bb" mkdir -p /tmp/diag-dev
    "$bb" mount -t devtmpfs devtmpfs /tmp/diag-dev || exit 1
    exec >/tmp/diag-dev/ttyGS0 2>&1
    "$bb" umount -l /tmp/diag-dev
    "$bb" dmesg
    for key in init.svc.servicemanager init.svc.adbd init.svc.recovery sys.usb.config sys.usb.state sys.usb.ffs.ready sys.usb.ffs.mtp.ready; do
        echo "V22 $key=$(/system/bin/getprop "$key" 2>/dev/null)"
    done
    "$bb" cat /proc/sys/kernel/random/boot_id
    "$bb" ls -l /dev/usb-ffs/* /config/usb_gadget/g1/configs/b.1
) &
