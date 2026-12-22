# TB371FC 构建和发布

在 Linux 上使用仓库锁定的 Rust 工具链、Android NDK r29、cargo-ndk、Python 3.9+、secilc 3.12、readelf 和 zip。以下命令从仓库根目录运行。无需另外克隆 Skyward 或重复打补丁。

## 构建

```sh
python3 port/tests/check-init.py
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

- port/inputs/boot_a_qc13_dsi3_perm.img 提供内核、设备树、驱动和固件。脚本按 SHA-256 核对来源。
- port/c17-base/sys 和 vnd 为系统与厂商文件树，同一基线的 CIL 源文件放在 port/c17-cil，输入列表见 diag/policy.sh。
- port/c17-adbd/extract 和 port/c17-extra 提供 ADB 及依赖。具体清单见 scripts/build-base-ramdisk.py。

仅供本地诊断时，先运行 `DIAGNOSTIC=1 bash port/diag/policy.sh`，然后执行 `bash port/diag/build.sh`。输出位于 port/out/diag-v28。收紧策略后，发布前须执行 `python3 port/tests/check-image.py port/out/diag-v28/recovery.img`。此检查从源文件重新编译并对比策略。有宽容域、调试属性或非预期启动脚本时禁止分发。检查不替代实机验收与组件许可核对。

## 更新约定

设备查询 [最新正式版](https://api.github.com/repos/xiuyityer/Skyward-TB371FC/releases/latest)，不读取 ROM 的 OTA 地址。Cargo.toml 和 Cargo.lock 与上游正式版保持一致，设备构建号由 crates/skyward-net/src/github.rs 中的 PORT_BUILD 指定。首次发布可使用 vX.Y.Z，同一上游版本的后续构建采用 vX.Y.Z+tb371fc.N 标签，N 为递增的设备构建号。资产名称中的标签必须与 GitHub 上的实际标签完全一致。草稿和预发布版本不用于稳定更新。

可安装版本只附加一个匹配的 `skyward-vX.Y.Z-tb371fc-构建名.zip`。ZIP 根目录仅放一个同名 .img。不要上传本仓库的诊断产物。取得组件分发许可并完成安全和实机验收后，先在对应版本源码下执行以下检查，再发布经过验证的包。

```sh
cargo run --locked -p skyward-install --example check_tb371fc -- "$ZIP"
```

检查包内镜像大小、格式和设备标识。发布后核对 GitHub 返回的资产名、大小和 digest 与本地 SHA-256。设备沿用上游下载校验，并且仅在下一启动槽为 A 时允许 TB371FC 写入 recovery_a。GitHub 摘要不提供独立发行者签名。仅发布源码时不附带匹配的 ZIP，设备不会把源码当作更新。不要在已有可安装发布之后用纯源码版覆盖 latest。
