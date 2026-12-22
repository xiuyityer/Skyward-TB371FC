![Skyward Recovery](assets/hero.jpg)

# Skyward Recovery · Lenovo TB371FC

**Kirk Lin · 酷安 xiuyiqra**

[版本发布](https://github.com/xiuyityer/Skyward-TB371FC/releases) · [构建与更新](port/README.md) · [上游文档](UPSTREAM.md) · [AGPL-3.0-or-later](LICENSE)

这是联想 TB371FC（spinel）的独立 Skyward 移植，面向 ColorOS 17 和 Linux 6.18.65。原作来自 [Kirk Lin 的 Skyward](https://github.com/kirklin/skyward/tree/99785c206255ca791ecbda7babbb6be8f42b0d2b)，酷安 xiuyiqra 维护本机型适配。保留上游历史和许可。2026-12-22 的移植修改已合入 crates，设备配置和打包脚本在 port。

**上游版本 0.6.1，TB371FC 构建 28，测试中。** 旧 v0.6.2 是移植仓库的历史源码标签。构建 23 起，版本号跟随上游，设备构建序号单独递增。旧 v0.6.2 客户端无法自动切换到较低版本。GitHub 的 Source code 是源码，不能刷入。

当前测试策略仍对 recovery 域启用诊断模式。请勿分发测试镜像或用于其他型号、B 槽、原厂 4.19 内核。ADB 和文件传输在每次启动时关闭，脚本 ZIP 签名校验默认开启。

## 实机进度

| 项目 | TB371FC 测试记录 |
| --- | --- |
| 显示与触控 | 2944×1840、120 Hz，触控旋转 270° |
| USB | ADB 与 MTP 并行，文件上传、读回和删除通过 |
| 数据分区 | 当前 ColorOS 用户可打开内部存储，独立锁屏凭据场景待测 |
| 网络 | Wi-Fi 获取地址、联网重试和时间同步通过 |
| 更新 | 本仓库 GitHub Releases，尚未公开分发可刷镜像 |

上表硬件结果来自 v21 和 v22 基线。0.6.1 诊断构建 26 已验证系统进入 Enforcing、厂商服务协商和 WLAN 联网，仍需验证去掉串口后的构建。上游其他设备配置和示例仅供参考。
