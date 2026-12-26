use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};
use skyward_config::ramdisk as paths;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

mod avb;
mod described;

use skyward_bootimg::{AnyBootImage, BootImage, BootImageV2, Ramdisk, RamdiskFormat};

/// Builds Skyward recovery images from a device's own stock images.
#[derive(Parser)]
#[command(name = "skyward-pack")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print an image's header and the files in its ramdisk.
    List { image: PathBuf },
    /// Write one ramdisk file to stdout.
    Cat { image: PathBuf, path: String },
    /// Unpack and pack an image's ramdisk unchanged, to check that a rebuilt
    /// archive keeps every entry.
    Repack { image: PathBuf, out: PathBuf },
    /// Join a kernel and another image's ramdisk into one boot image.
    Boot {
        /// Image holding the kernel (the device's boot partition).
        #[arg(long)]
        kernel: PathBuf,
        /// Image holding the ramdisk.
        #[arg(long)]
        ramdisk: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build a Skyward recovery image on top of the device's stock recovery:
    /// its init, adbd, SELinux policy and libraries stay, the recovery
    /// service becomes Skyward. The image fills the whole partition and ends
    /// in an unsigned AVB footer of its own.
    Recovery {
        /// The device's stock recovery image: the whole partition, as the
        /// phone or a full update package holds it, ending in its AVB footer.
        #[arg(long)]
        stock: PathBuf,
        /// Skyward built for the device (aarch64-linux-android).
        #[arg(long)]
        binary: PathBuf,
        /// The first program of a system installed beside the installed
        /// one, skyward-system-init built for the device and linked
        /// statically.
        #[arg(long)]
        system_init: PathBuf,
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// The UI typeface.
        #[arg(long)]
        font: PathBuf,
        /// The terminal's monospaced typeface.
        #[arg(long)]
        mono: PathBuf,
        /// The monospaced typeface's licence, which goes with it.
        #[arg(long)]
        mono_license: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build a Skyward recovery image for a pre-GKI boot header v0-v2 device
    /// (such as Lenovo TB371FC on ACK 6.18.65), reusing the verified kernel,
    /// DTB, early modules and firmware from `--kernel-boot` and layering a
    /// clean recovery userspace ramdisk from `--base-ramdisk`.
    RecoveryV2 {
        /// Verified boot image (header v0-v2) carrying the target kernel, DTB,
        /// `/lib/modules/`, `/lib/firmware/` and helper tools.
        #[arg(long)]
        kernel_boot: PathBuf,
        /// Minimal clean recovery userspace ramdisk (gzip, lz4 legacy or raw cpio).
        #[arg(long)]
        base_ramdisk: PathBuf,
        /// Optional stage-0 init script injected at `/skyward/init-stage0.sh`
        /// and selected via `rdinit=/skyward/init-stage0.sh`.
        #[arg(long)]
        stage0_init: Option<PathBuf>,
        /// Optional USB configfs init snippet injected at `system/etc/init/skyward-usb.rc`.
        #[arg(long)]
        usb_rc: Option<PathBuf>,
        /// Skyward built for the device (aarch64-linux-android).
        #[arg(long)]
        binary: PathBuf,
        /// Optional statically linked `skyward-system-init` binary.
        #[arg(long)]
        system_init: Option<PathBuf>,
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// The UI typeface.
        #[arg(long)]
        font: PathBuf,
        /// The terminal's monospaced typeface.
        #[arg(long)]
        mono: PathBuf,
        /// The monospaced typeface's licence, which goes with it.
        #[arg(long)]
        mono_license: PathBuf,
        /// Ramdisk prefixes inherited from `--kernel-boot`.
        #[arg(long = "inherit-prefix")]
        inherit_prefixes: Vec<String>,
        /// Optional target recovery partition size in bytes; when given, append
        /// an unsigned AVBf hash footer matching that size.
        #[arg(long)]
        partition_size: Option<usize>,
        /// Compress the output ramdisk with legacy LZ4 instead of gzip.
        #[arg(long)]
        lz4: bool,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print the stock build a device's recovery is made on, as lines of
    /// name=value: its version, where its full update package is, and the
    /// SHA-256 of the recovery partition in that package. Given somewhere
    /// to write it, also take that partition out of the package on its
    /// server, reading only what the partition takes, and write it there
    /// once its SHA-256 is that one.
    Stock {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// Where to write the stock recovery image.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Take what a device's own partitions say of the programs they carry
    /// out of its stock build's full update package on its server: the
    /// init scripts, the service descriptions, the accounts and the build
    /// properties of each partition that carries such programs, written
    /// under `out` as the partition and then the path in it. Only the
    /// parts of the package that hold these files are downloaded, each
    /// checked against the package's own sum of it.
    Described {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// A partition to take them out of; vendor, odm and system_ext
        /// when none is named.
        #[arg(long = "partition")]
        partitions: Vec<String>,
        /// The folder to write the files under, which is not there yet.
        #[arg(long)]
        out: PathBuf,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::List { image } => list(&image),
        Cmd::Cat { image, path } => {
            let img = AnyBootImage::read(&image)?;
            let rd = Ramdisk::decode_any(img.ramdisk())?;
            let e = rd.find(&path).with_context(|| format!("{path} is not in the ramdisk"))?;
            std::io::stdout().write_all(&e.data)?;
            Ok(())
        }
        Cmd::Repack { image, out } => {
            let mut img = AnyBootImage::read(&image)?;
            let fmt = RamdiskFormat::detect(img.ramdisk()).context("unknown ramdisk format")?;
            let rd = Ramdisk::decode_any(img.ramdisk())?;
            let encoded = match fmt {
                RamdiskFormat::Gzip => rd.encode_gzip()?,
                RamdiskFormat::Lz4Legacy => rd.encode()?,
                RamdiskFormat::Uncompressed => rd.archive()?,
            };
            img.set_ramdisk(encoded);
            write_any(&out, &img, &img.to_bytes()?)
        }
        Cmd::Boot { kernel, ramdisk, out } => {
            let mut img = AnyBootImage::read(&ramdisk)?;
            img.set_kernel(AnyBootImage::read(&kernel)?.kernel().to_vec());
            write_any(&out, &img, &img.to_bytes()?)
        }
        Cmd::Recovery { stock, binary, system_init, config, font, mono, mono_license, out } => {
            let size = partition_size(&stock)?;
            let mut img = BootImage::read(&stock)?;
            let mut rd = Ramdisk::decode(&img.ramdisk)?;
            // A stock recovery ramdisk has no third-party tree; refuse to build
            // on top of another custom recovery.
            if let Some(e) = rd.entries.iter().find(|e| e.name == "FFiles" || e.name.starts_with("twres")) {
                anyhow::bail!("{} holds {}, which is not a stock recovery", stock.display(), e.name);
            }
            let read = |p: &PathBuf| std::fs::read(p).with_context(|| format!("read {}", p.display()));
            skyward_config::DeviceConfig::load(&config)?;
            rd.replace(paths::RECOVERY, read(&binary)?)?;
            // Install scripts look for the commands a stock recovery lacks
            // among its programs, and its unzip there too, a link to ziptool
            // until it points here; the recovery binary is each of them.
            let (_, recovery) = paths::RECOVERY.rsplit_once('/').expect("the recovery binary is in a folder");
            for command in paths::COMMANDS {
                rd.link(command, recovery)?;
            }
            rd.add(paths::SYSTEM_INIT, 0o755, read(&system_init)?)?;
            rd.add(paths::CONFIG, 0o644, read(&config)?)?;
            rd.add(paths::FONT, 0o644, read(&font)?)?;
            rd.add(paths::MONO, 0o644, read(&mono)?)?;
            rd.add(paths::MONO_LICENSE, 0o644, read(&mono_license)?)?;
            // A stock ramdisk may run logd without any scheduling profiles,
            // and logd stops as soon as it cannot find the one it asks for.
            if rd.find(paths::TASK_PROFILES).is_none() {
                rd.add(paths::TASK_PROFILES, 0o644, TASK_PROFILES.to_vec())?;
            }
            rd.add(paths::MTP_RC, 0o644, MTP_RC.to_vec())?;
            // On an unlocked device adbd keeps root when ro.secure is 0 and
            // lets any computer in without authorization when ro.adb.secure is
            // 0; init lets a later line of a property file override an earlier
            // one. update_engine refuses a package built before the recovery
            // itself unless both of the last two are set; the recovery checks
            // packages against the installed system instead.
            let stock_props = &rd
                .find(paths::PROP_DEFAULT)
                .with_context(|| format!("{} is not in the ramdisk", paths::PROP_DEFAULT))?
                .data;
            let mut props = without(stock_props, &BUILD_VERSION);
            props.extend_from_slice(b"\nro.secure=0\nro.adb.secure=0\nro.debuggable=1\nro.ota.allow_downgrade=true\n");
            rd.replace(paths::PROP_DEFAULT, props)?;
            img.ramdisk = rd.encode()?;
            let bytes = img.to_bytes()?;
            // The bootloader holds the rollback index of each partition
            // against the one stored on the phone: the stock recovery set
            // the bar the built recovery has to keep up with, as an index
            // below it is refused as a rollback even unlocked.
            let rollback_index = avb::stock_rollback_index(&std::fs::read(&stock).with_context(|| format!("read {}", stock.display()))?)
                .with_context(|| format!("{} has no vbmeta image the rollback index is read of", stock.display()))?;
            write(&out, &img, &avb::footed(&bytes, "recovery", size, &Sha256::digest(&bytes), rollback_index)?)
        }
        Cmd::RecoveryV2 {
            kernel_boot,
            base_ramdisk,
            stage0_init,
            usb_rc,
            binary,
            system_init,
            config,
            font,
            mono,
            mono_license,
            inherit_prefixes,
            partition_size,
            lz4,
            out,
        } => {
            validate_out_path(&out)?;
            let mut img = BootImageV2::read(&kernel_boot)?;
            let kernel_rd = Ramdisk::decode_any(&img.ramdisk).context("decode ramdisk from --kernel-boot")?;
            let base_bytes = std::fs::read(&base_ramdisk).with_context(|| format!("read {}", base_ramdisk.display()))?;
            let mut rd = Ramdisk::decode_any(&base_bytes).context("decode --base-ramdisk")?;
            if let Some(e) = rd.entries.iter().find(|e| e.name == "FFiles" || e.name.starts_with("twres")) {
                anyhow::bail!("{} holds {}, which is not a clean base ramdisk", base_ramdisk.display(), e.name);
            }
            ensure!(
                rd.find("init").is_some() || rd.find("system/bin/init").is_some(),
                "{} contains neither init nor system/bin/init",
                base_ramdisk.display()
            );
            let default_prefixes = ["lib/modules", "lib/firmware", "bin/busybox", "fstab.tb371fc"];
            let prefixes: Vec<&str> = if inherit_prefixes.is_empty() {
                default_prefixes.to_vec()
            } else {
                inherit_prefixes.iter().map(String::as_str).collect()
            };
            let copied = merge_inherited(&mut rd, &kernel_rd, &prefixes);
            println!("inherited {copied} entries from {} using prefixes {prefixes:?}", kernel_boot.display());

            let read = |p: &PathBuf| std::fs::read(p).with_context(|| format!("read {}", p.display()));
            skyward_config::DeviceConfig::load(&config)?;
            if rd.find(paths::RECOVERY).is_some() {
                rd.replace(paths::RECOVERY, read(&binary)?)?;
            } else {
                rd.add(paths::RECOVERY, 0o750, read(&binary)?)?;
            }
            let (_, recovery) = paths::RECOVERY.rsplit_once('/').expect("the recovery binary is in a folder");
            for command in paths::COMMANDS {
                rd.link(command, recovery)?;
            }
            if let Some(sys_init) = &system_init {
                rd.add(paths::SYSTEM_INIT, 0o755, read(sys_init)?)?;
            }
            rd.add(paths::CONFIG, 0o644, read(&config)?)?;
            rd.add(paths::FONT, 0o644, read(&font)?)?;
            rd.add(paths::MONO, 0o644, read(&mono)?)?;
            rd.add(paths::MONO_LICENSE, 0o644, read(&mono_license)?)?;
            if rd.find(paths::TASK_PROFILES).is_none() {
                rd.add(paths::TASK_PROFILES, 0o644, TASK_PROFILES.to_vec())?;
            }
            if rd.find(paths::MTP_RC).is_none() {
                rd.add(paths::MTP_RC, 0o644, MTP_RC.to_vec())?;
            }
            if let Some(usb_rc) = &usb_rc {
                let target = "system/etc/init/skyward-usb.rc";
                if rd.find(target).is_some() {
                    rd.replace(target, read(usb_rc)?)?;
                } else {
                    rd.add(target, 0o644, read(usb_rc)?)?;
                }
            }
            if let Some(stage0) = &stage0_init {
                let target = "skyward/init-stage0.sh";
                if rd.find(target).is_some() {
                    rd.replace(target, read(stage0)?)?;
                } else {
                    rd.add(target, 0o755, read(stage0)?)?;
                }
                let updated = replace_rdinit(&img.cmdline(), "/skyward/init-stage0.sh");
                img.set_cmdline(&updated)?;
            }
            let entry = rd.find(paths::PROP_DEFAULT).context("missing prop.default in v2 recovery")?;
            let mut keys = BUILD_VERSION.to_vec();
            keys.extend(["ro.secure", "ro.adb.secure", "ro.debuggable", "ro.ota.allow_downgrade", "persist.sys.usb.config"]);
            let mut props = without(&entry.data, &keys);
            props.extend_from_slice(b"\nro.secure=1\nro.adb.secure=1\nro.debuggable=0\nro.ota.allow_downgrade=false\npersist.sys.usb.config=none\n");
            rd.replace(paths::PROP_DEFAULT, props)?;
            img.ramdisk = if lz4 { rd.encode()? } else { rd.encode_gzip()? };
            let bytes = img.to_bytes()?;
            let final_bytes = match partition_size {
                Some(size) => avb::footed(&bytes, "recovery", size, &Sha256::digest(&bytes), 0)?,
                None => bytes,
            };
            println!("status=BUILD_ONLY (do not flash protected recovery_a without explicit authorization)");
            write_v2(&out, &img, &final_bytes)
        }
        Cmd::Stock { config, out } => {
            let stock = skyward_config::DeviceConfig::load(&config)?.stock.with_context(|| format!("{} names no stock build", config.display()))?;
            println!("version={}\npackage={}\nrecovery={}", stock.version, stock.package, stock.recovery);
            match out {
                Some(out) => take_stock_recovery(&stock, &out),
                None => Ok(()),
            }
        }
        Cmd::Described { config, partitions, out } => {
            let stock = skyward_config::DeviceConfig::load(&config)?.stock.with_context(|| format!("{} names no stock build", config.display()))?;
            let partitions = if partitions.is_empty() { skyward_programs::phone::PARTITIONS.map(str::to_string).to_vec() } else { partitions };
            described::take(&stock.package, &partitions, &out)
        }
    }
}

/// The partition a recovery is made on, as a full update package names it.
const RECOVERY: &str = "recovery";

/// Take the recovery partition out of the stock build's full update package
/// on its server, reading only what that partition takes of it, and write it
/// to `out` once its SHA-256 is the one the configuration names.
fn take_stock_recovery(stock: &skyward_config::Stock, out: &Path) -> Result<()> {
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
    // Taken out beside where it goes, so it is moved there whole.
    let work = tempfile::Builder::new().prefix(".stock").tempdir_in(parent).with_context(|| format!("make a folder in {}", parent.display()))?;
    let payload = unpayload::Payload::open_url(&stock.package).with_context(|| format!("open {}", stock.package))?;
    let options = unpayload::ExtractOptions { output_dir: work.path().to_path_buf(), partitions: vec![RECOVERY.into()], ..Default::default() };
    let report = |event: unpayload::Event<'_>| match event {
        unpayload::Event::Started { partitions } => {
            for (name, bytes) in partitions {
                println!("taking {name} out of the package: {bytes} bytes");
            }
        }
        unpayload::Event::Extracted(image) => println!("took {} out: {} bytes", image.partition, image.size),
        unpayload::Event::Progress { .. } => {}
    };
    let taken = payload.extract(&options, &report).with_context(|| format!("take {RECOVERY} out of {}", stock.package))?;
    let image = taken.iter().find(|i| i.partition == RECOVERY).with_context(|| format!("{} holds no {RECOVERY} partition", stock.package))?;
    let sum = hex::encode(image.sha256.as_deref().context("the package's own sum of the image was not checked")?);
    ensure!(sum == stock.recovery, "the {RECOVERY} partition in {} has the SHA-256 {sum}, where the configuration names {}", stock.package, stock.recovery);
    std::fs::rename(&image.path, out).with_context(|| format!("move {} to {}", image.path.display(), out.display()))?;
    println!("wrote {} ({} bytes), its SHA-256 the one the configuration names", out.display(), image.size);
    Ok(())
}

/// The size of the partition `stock` fills: all of it, as the phone and a
/// full update package hold it, which its AVB footer ends.
fn partition_size(stock: &Path) -> Result<usize> {
    let mut file = File::open(stock).with_context(|| format!("open {}", stock.display()))?;
    let size = file.metadata().with_context(|| format!("stat {}", stock.display()))?.len();
    let mut magic = [0u8; 4];
    if size >= 64 {
        file.seek(SeekFrom::Start(size - 64)).with_context(|| format!("seek in {}", stock.display()))?;
        file.read_exact(&mut magic).with_context(|| format!("read {}", stock.display()))?;
    }
    ensure!(
        &magic == b"AVBf",
        "{} does not end in an AVB footer; give the whole recovery partition, as the phone or a full update package holds it",
        stock.display()
    );
    Ok(usize::try_from(size)?)
}

/// What a recovery image says about the build it is: the version and patch
/// levels of its own ramdisk's system and vendor partition, which are older
/// than those installed beside it whenever the phone has taken an update.
/// The phone's secure services read these to tell the secure world which
/// build is running, and keys the installed system made are refused when
/// they say the wrong one, so they are left out here for the recovery to
/// fill in from the installed system once it has that mounted.
const BUILD_VERSION: [&str; 3] = ["ro.build.version.release", "ro.build.version.security_patch", "ro.vendor.build.security_patch"];

/// The scheduling profiles a recovery's programs look up by name. A
/// recovery's cgroup setup mounts no controllers, so of all a system's
/// profiles do, only the timer slack applies here.
const TASK_PROFILES: &[u8] = include_bytes!("task_profiles.json");

/// The init rules that give the USB port file transfer, beside adb or
/// alone, which a stock recovery does not offer.
const MTP_RC: &[u8] = include_bytes!("mtp.rc");

/// A property file without the lines that set any of `names`.
fn without(props: &[u8], names: &[&str]) -> Vec<u8> {
    let mut out = Vec::with_capacity(props.len());
    for line in props.split_inclusive(|b| *b == b'\n') {
        let key = line.split(|b| *b == b'=').next().unwrap_or_default();
        if !names.iter().any(|n| n.as_bytes() == key) {
            out.extend_from_slice(line);
        }
    }
    out
}

/// Refuse writing directly to a block device path such as `/dev/block/...`.
fn validate_out_path(out: &Path) -> Result<()> {
    ensure!(!out.starts_with("/dev"), "refusing to write directly to device path {}", out.display());
    Ok(())
}

/// Copy entries from `src` whose paths equal or sit under any prefix in
/// `prefixes` into `dst`, creating missing parent directories and skipping
/// names that already exist in `dst`.
fn merge_inherited(dst: &mut Ramdisk, src: &Ramdisk, prefixes: &[&str]) -> usize {
    let mut copied = 0;
    for entry in &src.entries {
        let wanted = prefixes.iter().any(|p| entry.name == *p || entry.name.starts_with(&format!("{p}/")));
        if wanted && dst.find(&entry.name).is_none() {
            let parts: Vec<&str> = entry.name.split('/').collect();
            let mut parent = String::new();
            for part in &parts[..parts.len().saturating_sub(1)] {
                if !parent.is_empty() {
                    parent.push('/');
                }
                parent.push_str(part);
                if dst.find(&parent).is_none() {
                    if let Some(parent_entry) = src.find(&parent) {
                        dst.entries.push(parent_entry.clone());
                        copied += 1;
                    }
                }
            }
            dst.entries.push(entry.clone());
            copied += 1;
        }
    }
    copied
}

/// Replace an existing `rdinit=...` argument in a kernel command line, or
/// append one if absent.
fn replace_rdinit(cmdline: &str, init_path: &str) -> String {
    let target = format!("rdinit={init_path}");
    let mut seen = false;
    let mut tokens: Vec<String> = cmdline
        .split_whitespace()
        .map(|tok| {
            if tok.starts_with("rdinit=") {
                seen = true;
                target.clone()
            } else {
                tok.to_string()
            }
        })
        .collect();
    if !seen {
        tokens.push(target);
    }
    tokens.join(" ")
}

/// Write `bytes`, the image `img` makes, to `out`.
fn write(out: &Path, img: &BootImage, bytes: &[u8]) -> Result<()> {
    std::fs::write(out, bytes).with_context(|| format!("write {}", out.display()))?;
    println!(
        "wrote {} ({} bytes kernel, {} bytes ramdisk, {} bytes in all)",
        out.display(),
        img.kernel.len(),
        img.ramdisk.len(),
        bytes.len()
    );
    Ok(())
}

fn write_v2(out: &Path, img: &BootImageV2, bytes: &[u8]) -> Result<()> {
    std::fs::write(out, bytes).with_context(|| format!("write {}", out.display()))?;
    println!(
        "wrote {} (v{}, {} bytes kernel, {} bytes ramdisk, {} bytes dtb, {} bytes in all)",
        out.display(),
        img.header.header_version(),
        img.kernel.len(),
        img.ramdisk.len(),
        img.dtb.len(),
        bytes.len()
    );
    Ok(())
}

fn write_any(out: &Path, img: &AnyBootImage, bytes: &[u8]) -> Result<()> {
    match img {
        AnyBootImage::V2(v2) => write_v2(out, v2, bytes),
        AnyBootImage::V3(v3) => write(out, v3, bytes),
    }
}

fn list(image: &Path) -> Result<()> {
    let img = AnyBootImage::read(image)?;
    let (osver, dtb_len) = match &img {
        AnyBootImage::V2(v2) => (v2.header.osversionpatch, v2.dtb.len()),
        AnyBootImage::V3(v3) => (v3.header.osversionpatch, 0),
    };
    println!(
        "header v{}  kernel {} bytes  ramdisk {} bytes  dtb {} bytes  {:?}",
        img.header_version(),
        img.kernel().len(),
        img.ramdisk().len(),
        dtb_len,
        osver
    );
    if img.ramdisk().is_empty() {
        return Ok(());
    }
    let rd = Ramdisk::decode_any(img.ramdisk())?;
    for e in &rd.entries {
        println!("{:06o} {:>5}:{:<5} {:>10}  {}", e.mode, e.uid, e.gid, e.data.len(), e.name);
    }
    println!("{} entries", rd.entries.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_that_set_a_name_are_the_only_ones_left_out() {
        let props = b"ro.build.id=TQ\nro.build.version.release=13\nro.build.version.release_or_codename=13\nro.product.name=ishtar\n\
ro.vendor.build.security_patch=2026-10-01\nro.vendor.build.security_patch_level=1\n";
        let out = without(props, &BUILD_VERSION);
        let text = String::from_utf8(out).expect("property files are text");
        assert!(!text.contains("ro.build.version.release=13"));
        assert!(!text.contains("ro.vendor.build.security_patch=2026-10-01"), "the vendor partition's patch level is left out too");
        assert!(text.contains("ro.build.version.release_or_codename=13"), "a longer name is left alone");
        assert!(text.contains("ro.vendor.build.security_patch_level=1"), "a longer name is left alone");
        assert!(text.contains("ro.build.id=TQ") && text.contains("ro.product.name=ishtar"));
    }

    #[test]
    fn the_profiles_name_all_the_recovery_asks_for() {
        let profiles: serde_json::Value = serde_json::from_slice(TASK_PROFILES).expect("the profiles are JSON");
        let names = |key: &str| -> Vec<String> {
            profiles[key].as_array().expect("a list").iter().map(|p| p["Name"].as_str().expect("a name").to_string()).collect()
        };
        let (plain, aggregate) = (names("Profiles"), names("AggregateProfiles"));
        // What libprocessgroup asks for when a program sets its scheduling
        // policy, and what the recovery's own init scripts give logd.
        let asked = [
            "SCHED_SP_DEFAULT",
            "SCHED_SP_BACKGROUND",
            "SCHED_SP_FOREGROUND",
            "SCHED_SP_TOP_APP",
            "SCHED_SP_SYSTEM",
            "SCHED_SP_RT_APP",
            "CPUSET_SP_DEFAULT",
            "CPUSET_SP_BACKGROUND",
            "CPUSET_SP_FOREGROUND",
            "CPUSET_SP_TOP_APP",
            "CPUSET_SP_SYSTEM",
            "CPUSET_SP_RESTRICTED",
            "BlkIOBackground",
            "BlkIOForeground",
            "ServiceCapacityLow",
        ];
        for name in asked {
            assert!(plain.iter().chain(&aggregate).any(|n| n == name), "{name} is missing");
        }
        for a in profiles["AggregateProfiles"].as_array().expect("a list") {
            for part in a["Profiles"].as_array().expect("a list") {
                let part = part.as_str().expect("a name");
                assert!(plain.iter().any(|n| n == part), "{} is made of {part}, which is not a profile", a["Name"]);
            }
        }
    }

    #[test]
    fn the_partition_is_as_large_as_a_stock_image_ending_in_its_footer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recovery.img");
        let mut whole = vec![0u8; 8192];
        whole[8192 - 64..8192 - 60].copy_from_slice(b"AVBf");
        std::fs::write(&path, &whole).unwrap();
        assert_eq!(partition_size(&path).unwrap(), 8192);
        std::fs::write(&path, &whole[..8000]).unwrap();
        assert!(partition_size(&path).is_err(), "an image cut short of its partition's end");
        std::fs::write(&path, b"AVBf").unwrap();
        assert!(partition_size(&path).is_err(), "too short to end in a footer");
    }

    #[test]
    fn a_file_without_a_last_newline_keeps_its_last_line() {
        let out = without(b"a=1\nro.build.version.release=13", &BUILD_VERSION);
        assert_eq!(out, b"a=1\n");
        let kept = without(b"a=1\nb=2", &BUILD_VERSION);
        assert_eq!(kept, b"a=1\nb=2");
    }

    #[test]
    fn recovery_v2_keeps_the_base_module_and_inherits_its_load_list() {
        let charger = "lib/modules/pm8150b/qcom_pm8150b_charger.ko";
        let load = "lib/modules/pm8150b/modules.load";
        let mut boot = Ramdisk { entries: Vec::new() };
        boot.add(charger, 0o644, b"qc4v13".to_vec()).unwrap();
        boot.add(load, 0o644, b"qcom_pm8150b_charger.ko\n".to_vec()).unwrap();
        let mut base = Ramdisk { entries: Vec::new() };
        base.add(charger, 0o644, b"v7".to_vec()).unwrap();

        merge_inherited(&mut base, &boot, &["lib/modules"]);
        assert_eq!(base.entries.iter().filter(|e| e.name == charger).count(), 1);
        assert_eq!(base.find(charger).unwrap().data, b"v7");
        assert_eq!(base.find(load).unwrap().data, boot.find(load).unwrap().data);
    }

    #[test]
    fn recovery_v2_helpers_replace_rdinit_inherit_and_guard_dev() {
        assert_eq!(
            replace_rdinit("console=ttyMSM0 rdinit=/init androidboot.hardware=tb371fc", "/skyward/init-stage0.sh"),
            "console=ttyMSM0 rdinit=/skyward/init-stage0.sh androidboot.hardware=tb371fc"
        );
        assert_eq!(
            replace_rdinit("console=ttyMSM0 androidboot.hardware=tb371fc", "/skyward/init-stage0.sh"),
            "console=ttyMSM0 androidboot.hardware=tb371fc rdinit=/skyward/init-stage0.sh"
        );
        assert!(validate_out_path(Path::new("/dev/block/by-name/recovery_a")).is_err());
        assert!(validate_out_path(Path::new("out/skyward-tb371fc.img")).is_ok());

        let mut src = Ramdisk { entries: Vec::new() };
        src.add("lib/modules/nt36523_ts.ko", 0o644, b"ts".to_vec()).unwrap();
        src.add("lib/firmware/ath11k/amss.bin", 0o644, b"fw".to_vec()).unwrap();
        src.add("init", 0o755, b"boot-init".to_vec()).unwrap();
        let mut dst = Ramdisk { entries: Vec::new() };
        dst.add("init", 0o755, b"recovery-init".to_vec()).unwrap();
        let copied = merge_inherited(&mut dst, &src, &["lib/modules", "lib/firmware"]);
        assert_eq!(copied, 6);
        assert!(dst.find("lib").is_some_and(skyward_bootimg::Entry::is_dir));
        assert_eq!(dst.find("init").unwrap().data, b"recovery-init");
        assert_eq!(dst.find("lib/modules/nt36523_ts.ko").unwrap().data, b"ts");
        assert_eq!(dst.find("lib/firmware/ath11k/amss.bin").unwrap().data, b"fw");
    }
}
