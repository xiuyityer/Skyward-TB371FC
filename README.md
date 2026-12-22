![Skyward Recovery](assets/hero.jpg)

# Skyward Recovery · Lenovo TB371FC

**Kirk Lin · 酷安 xiuyiqra**

[版本发布](https://github.com/xiuyityer/Skyward-TB371FC/releases) · [构建与更新](port/README.md) · [上游文档](UPSTREAM.md) · [AGPL-3.0-or-later](LICENSE)

这是联想 TB371FC（spinel）的独立 Skyward 移植，面向 ColorOS 17 和 Linux 6.18.65。原作来自 [Kirk Lin 的 Skyward](https://github.com/kirklin/skyward/tree/99785c206255ca791ecbda7babbb6be8f42b0d2b)，酷安 xiuyiqra 维护本机型适配。保留上游历史和许可。2026-12-22 的移植修改已合入 crates，设备配置和打包脚本在 port。

**上游版本 0.6.1，TB371FC 构建 57（`v0.6.1+tb371fc.57`）。** 旧 v0.6.2 是移植仓库的历史源码标签。构建 23 起，版本号跟随上游，设备构建序号单独递增。旧 v0.6.2 客户端无法自动切换到较低版本，请手动刷入本版本后再使用在线更新。GitHub 的 Source code 是源码，不能刷入。

请勿将本镜像用于其他型号、B 槽或原厂 4.19 内核。构建 44 起 ADB 与文件传输（MTP）默认开启（可在设置中手动关闭），脚本 ZIP 签名校验默认开启；构建 57 完善了 `/linkerconfig/ld.config.txt` 分域库路径、`adbd -> shell` Enforcing 转换与 `boot@1.1` 槽位查询。

## 实机进度

| 项目 | TB371FC 测试记录 |
| --- | --- |
| 显示与触控 | 2944×1840、120 Hz，触控旋转 270° |
| 充电与快充 | 内置 `qc4v13`（QC 2.0/3.0）与 `smb1396_pps`（PD/PPS）驱动，适配高压快充图标显示 |
| USB | 默认开启 ADB 与 MTP（保留 `ro.adb.secure=1` 认证，`adb shell` 运行于 `u:r:shell:s0` Enforcing 域） |
| 数据分区 | 在分域硬件服务下解密并打开内部存储通过，其他锁屏方式待测 |
| 网络 | `wpa_supplicant` 运行于 `hal_wifi_supplicant_default` Enforcing 域，联网与 NTP 校时通过 |
| 更新 | 本仓库 GitHub Releases（`v0.6.1+tb371fc.57`），适配 `boot@1.1` HAL，仅在下一槽位为 A 时写入 `recovery_a` |

## SELinux 状态说明

内核全局、`init`、`adbd`、`ueventd`、`servicemanager`、`logd` 以及全部 7 项子服务（`hwservicemanager`、`qseecomd`、`ssgtzd`、`keymint`、`gatekeeper`、`boot@1.1`、`wpa_supplicant`）均运行于各自的 **SELinux Enforcing** 域并通过完整 `neverallow` 编译检查。仅 `recovery` 主进程域因复用 ColorOS 17 正常系统的 `plat_sepolicy.cil`（内含针对单进程 `recovery` 的 `vold`/`media_rw`/`functionfs`/`build_prop` 约束）保留 `(typepermissive recovery)`。
