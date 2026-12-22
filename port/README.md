# TB371FC 构建和发布

在 Linux 上使用仓库锁定的 Rust 工具链、Android NDK r29、cargo-ndk、Python 3、readelf 和 zip。以下命令从仓库根目录运行。无需另外克隆 Skyward 或重复打补丁。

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
- port/c17-base/sys 和 vnd 为系统与厂商文件树，port/c17-base/pol/skyward-recovery.sepolicy 为配套编译策略。
- port/c17-adbd/extract 和 port/c17-extra 提供 ADB 及依赖。具体清单见 scripts/build-base-ramdisk.py。

执行 `bash port/diag/build.sh`，输出位于 port/out/diag-v22。该步骤不刷机。

## 更新约定

设备查询 [最新正式版](https://api.github.com/repos/xiuyityer/Skyward-TB371FC/releases/latest)，不读取 ROM 的 OTA 地址。每次发布同步修改 Cargo.toml 和 Cargo.lock，以高于已安装版本的 vX.Y.Z 标记 GitHub 正式 Release。草稿和预发布版本不用于稳定更新。

可安装版本只附加一个匹配的 `skyward-vX.Y.Z-tb371fc-构建名.zip`。ZIP 根目录仅放一个同名 .img。不要上传本仓库的诊断产物。取得组件分发许可并完成安全和实机验收后，先在对应版本源码下执行以下检查，再发布经过验证的包。

```sh
cargo run --locked -p skyward-install --example check_tb371fc -- "$ZIP"
```

检查包内镜像大小、格式和设备标识。发布后核对 GitHub 返回的资产名、大小和 digest 与本地 SHA-256。设备沿用上游下载校验，并且仅在下一启动槽为 A 时允许 TB371FC 写入 recovery_a。GitHub 摘要不提供独立发行者签名。仅发布源码时不附带匹配的 ZIP，设备不会把源码当作更新。不要在已有可安装发布之后用纯源码版覆盖 latest。
