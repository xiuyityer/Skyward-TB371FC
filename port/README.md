# TB371FC 构建和发布

在 Linux 上使用仓库锁定的 Rust 工具链、Android NDK r29、cargo-ndk、Python 3.9+、secilc 3.12、readelf 和 zip。以下命令从仓库根目录运行。无需另外克隆 Skyward 或重复打补丁。

## 构建

```sh
python3 port/tests/check-init.py
cargo test --locked -p skyward-pack
cargo test --locked -p skyward-net --lib github::tests
cargo test --locked -p skyward-install --lib upgrade::tests
cargo ndk -t arm64-v8a --platform 30 build --locked --release -p skyward
RUSTFLAGS="-C target-feature=+crt-static" cargo ndk -t arm64-v8a --platform 30 build --locked --release -p skyward-system-init --target-dir target/system-init
cargo build --locked --release -p skyward-pack
mkdir -p port/out
cp target/release/skyward-pack port/out/skyward-pack-host
cp target/system-init/aarch64-linux-android/release/system-init port/out/
```

组装诊断镜像还需要自行准备同一基线的本地输入。仓库不含私有固件、分区镜像、原始日志或密钥。

- `port/inputs/boot_a_qc13_dsi3.img` 提供 [ACK 6.18.65 #2](618-boot-profile.json) 内核、设备树、驱动和固件。脚本按 SHA-256 核对来源。
- `port/inputs/qcom_pm8150b_charger_v25.ko` 提供 [PM8150B v7](#pm8150b-v7)。模块和 boot 镜像均只存于本地。
- port/c17-base/sys 和 vnd 为系统与厂商文件树，同一基线的 CIL 源文件放在 port/c17-cil，输入列表见 diag/policy.sh。
- port/c17-adbd/extract 和 port/c17-extra 提供 ADB 及依赖。具体清单见 scripts/build-base-ramdisk.py。

准备好输入后，从仓库根目录执行以下命令。构建脚本会调用 `check-image.py --diagnostic` 核对内核、充电模块和加载清单、USB 默认值、控制属性及更新渠道。通过后，`port/out/diag-v59/` 中的 `SHA256SUMS` 同时记录镜像、boot 输入、补丁和模块的摘要。

```sh
(cd port && sha256sum -c charger-v7.sha256)
DIAGNOSTIC=1 bash port/diag/policy.sh
bash port/diag/build.sh
```

## PM8150B v7

[0021 补丁](patches/tb371fc/0021-power-supply-qcom-pm8150b-fix-qc-5v5-and-hvdcp-opts-mask.patch) 同步自 TB371FC 内核移植提交 `c8b5a6889fa9f87ce8a81359f74e0d9dc1476cab`。[SHA-256 清单](charger-v7.sha256) 固定补丁原文和 ColorOS 17 V2.5 的 `6.18.65-tb371fc-coloros17` #4 模块。Skyward 直接打包已编译的模块。复核源码时，在匹配的内核树根目录使用 `git apply --check -p0` 检查该补丁，目标为 `drivers/power/supply/qcom_pm8150b_charger.c`，不要叠加到已应用 QC 改动的源码上。

v7 在专用充电口完成 USB 角色释放和 PHY 交接，QC3.0 逐步升压。12 V 档采用 10.5 V 进入、10.0 V 保持的回差，输入限流 1.65 A。认证时为电流采样留出 250 mA 瞬态余量。ColorOS 17 V2.5 配合 MC-208L 原装充电头的 20 W 档已实机验收（`DEVICE_VERIFIED`），记录中未出现跳档或误停。构建 59 的 recovery 仍需单独实测。

`build-base-ramdisk.py` 把 v7 写入 `/lib/modules/pm8150b/qcom_pm8150b_charger.ko`。`skyward-pack recovery-v2` 只继承基础 ramdisk 中缺少的条目，因而保留 #2 的 `modules.load`、SMB1396 PPS 和其余模块。stage-0 按原顺序加载，设备 TOML 无需再声明。输入缺失或摘要不符时应停止打包。若需恢复旧版，请使用构建 58 的源码及其原始输入重新构建。

## 更新约定

设备查询 [最新正式版](https://api.github.com/repos/xiuyityer/Skyward-TB371FC/releases/latest)，不读取 ROM 的 OTA 地址。Cargo.toml 和 Cargo.lock 与上游正式版保持一致，设备构建号由 crates/skyward-net/src/github.rs 中的 PORT_BUILD 指定。首次发布可使用 vX.Y.Z，同一上游版本的后续构建采用 vX.Y.Z+tb371fc.N 标签，N 为递增的设备构建号。资产名称中的标签必须与 GitHub 上的实际标签完全一致。草稿和预发布版本不用于稳定更新。

可安装版本只附加一个匹配的 `skyward-vX.Y.Z-tb371fc-构建名.zip`。ZIP 根目录仅放一个同名 .img。不要上传本仓库的诊断产物。取得组件分发许可并完成安全和实机验收后，先在对应版本源码下执行以下检查，再发布经过验证的包。

```sh
cargo run --locked -p skyward-install --example check_tb371fc -- "$ZIP"
```

检查包内镜像大小、格式和设备标识。发布后核对 GitHub 返回的资产名、大小和 digest 与本地 SHA-256。设备沿用上游下载校验，并且仅在下一启动槽为 A 时允许 TB371FC 写入 recovery_a。GitHub 摘要不提供独立发行者签名。仅发布源码时不附带匹配的 ZIP，设备不会把源码当作更新。不要在已有可安装发布之后用纯源码版覆盖 latest。
