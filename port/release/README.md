# TB371FC 本地构建工具

此工具包只提供源码和脚本，不含刷机镜像、字体、系统库、内核和设备固件。解压后先在根目录运行 `sha256sum -c SHA256SUMS`。校验和只检查文件完整性。请从可信来源取得工具包，并核对 REVISION 对应的提交。

1. 准备 [构建说明](../README.md) 所列 Linux 工具链和本机有权使用的匹配分区文件，放在 port/ 下。c17-cil 的输入文件名见 port/diag/policy.sh。
2. 将本地的 MiSansVF.ttf 和 KirkMono-Regular.ttf 放到 resources/fonts/，将已验证的 `qcom_pm8150b_charger_v25.ko` 放到 `port/inputs/`。脚本会检查两份字体、内核输入以及 [v7 补丁和模块](../charger-v7.sha256) 的 SHA-256。
3. 从解压目录运行 `bash port/release/assemble.sh`。正式构建要求所有域均为强制模式，若策略不满足条件会停止。仅本地测试时使用 `bash port/release/assemble.sh diagnostic`，该产物不可公开分发。
4. 本地镜像和清单位于 `port/out/diag-v59/`。脚本不会连接设备或执行刷写。保留在本地，不上传至 Releases。

维护者从干净的源码检出目录运行 `python3 port/release/kit.py`。脚本只读取 HEAD 中列入清单的文本，不跟随本地符号链接。工具包名称与系统更新器识别的格式分开，不能从 Skyward 直接安装。
