#!/bin/busybox sh
# TB371FC ACK 6.18.65 专属 Skyward 一阶段启动脚本 (rdinit=/skyward/init-stage0.sh)
# 依据已验证的 boot_a.img ramdisk /init 精炼而来，移除 ROM 专属调试逻辑（如 M463 lab disk）。

bb=/bin/busybox
"$bb" mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
"$bb" mount -t proc proc /proc 2>/dev/null || true
"$bb" mount -t sysfs sysfs /sys 2>/dev/null || true

log() {
    printf '<6>SKYWARD-TB371FC-STAGE0: %s\n' "$1" > /dev/kmsg 2>/dev/null || true
}

cmdline="$("$bb" cat /proc/cmdline 2>/dev/null || true)"
skip_adsp=0
load_venus=0
case " $cmdline " in
    *" skyward.skip_adsp=1 "*) skip_adsp=1 ;;
esac
case " $cmdline " in
    *" skyward.load_venus=1 "*) load_venus=1 ;;
esac

log "starting ACK 6.18.65 hardware bringup for Skyward recovery"

# 1. QCA6390 WLAN + BT（固件位于 initramfs /lib/firmware/ath11k/QCA6390/hw2.0/）
if [ -r /lib/modules/wlan/modules.load ]; then
    while read -r m; do
        [ -n "$m" ] || continue
        "$bb" insmod "/lib/modules/wlan/$m" 2>/dev/kmsg || log "WARN insmod wlan/$m"
    done < /lib/modules/wlan/modules.load
fi

# 2. 双 KTZ8866 背光 (panel0-backlight, max=255)、NT36523 面板/触控、MM8013 电量计、RTC
for m in tb371fc-ktz8866.ko panel-novatek-nt36523.ko nt36523_ts.ko mm8013.ko rtc-pm8xxx.ko; do
    if [ -r "/lib/modules/$m" ]; then
        "$bb" insmod "/lib/modules/$m" 2>/dev/kmsg || log "WARN insmod $m"
    fi
done

# 3. PM8150B 充电、ADC5、Type-C、PS5169、CTN730
if [ -r /lib/modules/pm8150b/modules.load ]; then
    while read -r m; do
        [ -n "$m" ] || continue
        "$bb" insmod "/lib/modules/pm8150b/$m" 2>/dev/kmsg || log "WARN insmod pm8150b/$m"
    done < /lib/modules/pm8150b/modules.load
fi
if [ -r /lib/modules/pm8150b/tb371fc_smb1396_pps.ko ]; then
    "$bb" insmod /lib/modules/pm8150b/tb371fc_smb1396_pps.ko 2>/dev/kmsg || log "WARN insmod tb371fc_smb1396_pps.ko"
fi

# 4. ADSP/SLPI（默认加载以保持与 boot_a 一致的子系统状态；可用 skyward.skip_adsp=1 跳过）
if [ "$skip_adsp" = "0" ] && [ -r /lib/modules/adsp/modules.load ]; then
    while read -r m; do
        [ -n "$m" ] || continue
        "$bb" insmod "/lib/modules/adsp/$m" 2>/dev/kmsg || log "WARN insmod adsp/$m"
    done < /lib/modules/adsp/modules.load
fi

# 5. Venus 媒体模块（recovery 默认不加载以节省内存与启动时间）
if [ "$load_venus" = "1" ] && [ -r /lib/modules/venus/modules.load ]; then
    while read -r m; do
        [ -n "$m" ] || continue
        "$bb" insmod "/lib/modules/venus/$m" 2>/dev/kmsg || log "WARN insmod venus/$m"
    done < /lib/modules/venus/modules.load
fi

# 6. 可选外围模块（overlay / SD 卡 / 温控 / 带宽监控）
for m in overlay.ko sdhci-msm.ko thermal-generic-adc.ko icc-bwmon.ko; do
    if [ -r "/lib/modules/$m" ]; then
        "$bb" insmod "/lib/modules/$m" 2>/dev/kmsg || log "WARN insmod $m"
    fi
done

# 7. 等待 phy0、/dev/dri/card0 与已启动的 remoteproc 就绪（最长 8 秒）
wrem=80
while [ "$wrem" -gt 0 ]; do
    phy_ok=0
    dri_ok=0
    rp_ok=1
    [ -d /sys/class/ieee80211/phy0 ] && phy_ok=1
    [ -e /dev/dri/card0 ] && dri_ok=1
    if [ "$skip_adsp" = "0" ] && [ -r /lib/modules/adsp/modules.load ]; then
        rp_cnt=0
        for rp in /sys/class/remoteproc/remoteproc*; do
            [ -r "$rp/state" ] || continue
            rp_cnt=$((rp_cnt + 1))
            if [ "$("$bb" cat "$rp/state" 2>/dev/null)" != "running" ]; then
                rp_ok=0
            fi
        done
        [ "$rp_cnt" -eq 0 ] && rp_ok=0
    fi
    if [ "$phy_ok" = "1" ] && [ "$dri_ok" = "1" ] && [ "$rp_ok" = "1" ]; then
        break
    fi
    if ! "$bb" usleep 100000 2>/dev/null; then
        "$bb" sleep 1
    fi
    wrem=$((wrem - 1))
done
[ -d /sys/class/ieee80211/phy0 ] && log "QCA6390 phy0 ready" || log "WARN: phy0 not ready within 8s"
[ -e /dev/dri/card0 ] && log "DRM /dev/dri/card0 ready" || log "WARN: /dev/dri/card0 not ready within 8s"
for rp in /sys/class/remoteproc/remoteproc*; do
    [ -r "$rp/state" ] || continue
    log "remoteproc $("$bb" basename "$rp") name=$("$bb" cat "$rp/name" 2>/dev/null) state=$("$bb" cat "$rp/state" 2>/dev/null)"
done

# 8. 交接给静态 /first_stage_init（ColorOS 17 的 /system/bin/init 不含 FirstStageMain，
#    直接以 argc==1 调用 /system/bin/init 会立即 SIGABRT）。
#    /first_stage_init 检测到 /system/bin/recovery 后会跳过 first_stage_mount，
#    挂载 /dev /proc /sys /sys/fs/selinux 并 exec /system/bin/init selinux_setup。
if [ -x /first_stage_init ]; then
    log "unmounting temporary /sys /proc /dev and handing off to /first_stage_init"
    "$bb" umount -l /sys/kernel/config 2>/dev/null || true
    "$bb" umount -l /sys 2>/dev/null || true
    "$bb" umount -l /proc 2>/dev/null || true
    "$bb" umount -l /dev 2>/dev/null || true
    exec /first_stage_init
elif [ -x /system/bin/init ]; then
    log "WARN: /first_stage_init missing; exec /system/bin/init selinux_setup"
    "$bb" mkdir -p /sys/fs/selinux
    "$bb" mount -t selinuxfs selinuxfs /sys/fs/selinux 2>/dev/null || true
    exec /system/bin/init selinux_setup
fi

"$bb" mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
log "ERROR: no recovery init found (/first_stage_init or /system/bin/init)"
exec "$bb" sh
