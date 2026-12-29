//! The part of installation shared by Android devices and file-backed tests.
use super::{Step, Store, DIRECT_SIZE};
use crate::boot::{self, Start};
use crate::package::{Contents, BOOT, INIT_BOOT, ROOT};
use crate::state::System;
use crate::store;
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use skyward_block::area::Area;
use skyward_vab::Slot;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::Path;
use zip::ZipArchive;

const CHUNK: usize = 1 << 20;

/// A missing partition is different from a broken link or a failed ioctl.
fn absent(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e).with_context(|| format!("stat {}", path.display())),
    }
}

pub(super) struct Partitions<'a> {
    pub dir: &'a Path,
    pub slot: Slot,
    pub boot: u64,
    pub init_boot: u64,
}

impl<'a> Partitions<'a> {
    pub fn probe(dir: &'a Path, slot: Slot, size: impl Fn(&Path) -> Result<u64>) -> Result<Self> {
        let boot = size(&store::partition(dir, store::BOOT, slot))?;
        ensure!(boot > 0, "the boot partition is empty");
        let path = store::partition(dir, store::INIT_BOOT, slot);
        let init_boot = if absent(&path)? {
            0
        } else {
            let bytes = size(&path)?;
            ensure!(bytes > 0, "the init_boot partition is empty");
            bytes
        };
        Ok(Self { dir, slot, boot, init_boot })
    }

    /// Check before creating either area, even for callers bypassing the UI.
    pub fn check_install(&self, contents: &Contents, size: u64, store: Option<&Store>) -> Result<()> {
        let direct = contents.manifest.direct_boot();
        store::check_mode(direct, self.init_boot, self.slot)?;
        if direct {
            ensure!(size == DIRECT_SIZE, "direct boot requires exactly {DIRECT_SIZE} bytes");
            ensure!(!contents.init_boot, "a direct-boot package cannot include init_boot.img");
        }
        ensure!(size >= contents.least(), "a root of {size} bytes is less than the {} the system takes", contents.least());
        ensure!(contents.boot <= self.boot, "the boot image is larger than the boot partition");
        if let Some(store) = store {
            ensure!((store.boot, store.init_boot) == (self.boot, self.init_boot), "the boot partitions no longer match the store");
        }
        Ok(())
    }

    /// The raw path never opens init_boot, constructs a Start, or changes boot.img.
    pub fn put<R: Read + Seek>(&self, zip: &mut ZipArchive<R>, contents: &Contents, root: &Area, program: &[u8], store: &Store, device: &Path) -> Result<System> {
        let manifest = &contents.manifest;
        let (init_boot, own_ramdisk) = if manifest.direct_boot() {
            (Vec::new(), None)
        } else {
            let start = Start { id: manifest.id.clone(), filesystem: manifest.filesystem.clone(), init: manifest.init.clone(), root: root.clone() };
            if contents.init_boot {
                let mut own = Vec::new();
                zip.by_name(INIT_BOOT).context("open init_boot.img")?.read_to_end(&mut own).context("read init_boot.img")?;
                let (image, own_ramdisk) = boot::with_start(&own, program, &start)?;
                (image, Some(own_ramdisk))
            } else {
                let template = fs::read(store::partition(self.dir, store::INIT_BOOT, self.slot)).context("read the phone's init_boot")?;
                (boot::init_boot(&template, program, &start)?, None)
            }
        };
        let mut image = zip.by_name(BOOT).context("open boot.img")?;
        let set = store::put(store, device, store::OTHER, &mut image, contents.boot, &init_boot)?;
        Ok(System {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            filesystem: manifest.filesystem.clone(),
            init: manifest.init.clone(),
            root: root.clone(),
            set,
            own_ramdisk,
            vendor_boot: sum_of(&store::partition(self.dir, "vendor_boot", self.slot), manifest.direct_boot())?,
            dtbo: sum_of(&store::partition(self.dir, "dtbo", self.slot), manifest.direct_boot())?,
        })
    }
}

/// A boot v2 device may lack vendor_boot and dtbo. Keep tracking any
/// present partition, and propagate errors reading it.
pub(super) fn sum_of(path: &Path, optional: bool) -> Result<String> {
    if optional && absent(path)? {
        return Ok(String::new());
    }
    let mut f = File::open(path).with_context(|| format!("open {}", path.display()))?;
    skyward_block::drop_cache(&f)?;
    let mut sum = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = f.read(&mut buf).with_context(|| format!("read {}", path.display()))?;
        if n == 0 {
            break;
        }
        sum.update(&buf[..n]);
    }
    Ok(hex::encode(sum.finalize()))
}

/// The mapped device exposes the data bytes alone, starting at byte zero.
pub(super) fn write_root<R: Read + Seek>(zip: &mut ZipArchive<R>, node: &Path, len: u64, progress: &mut dyn FnMut(Step)) -> Result<()> {
    let mut out = OpenOptions::new().read(true).write(true).open(node).with_context(|| format!("open {}", node.display()))?;
    let mut image = zip.by_name(ROOT).context("open rootfs.img")?;
    let mut buf = vec![0u8; CHUNK];
    let (mut sum, mut done) = (Sha256::new(), 0);
    while done < len {
        let n = (len - done).min(CHUNK as u64) as usize;
        image.read_exact(&mut buf[..n]).context("read rootfs.img")?;
        out.write_all(&buf[..n]).context("write the root")?;
        sum.update(&buf[..n]);
        done += n as u64;
        progress(Step::Writing { done, total: len * 2 });
    }
    out.sync_all().context("sync the root")?;
    skyward_block::drop_cache(&out)?;
    out.rewind()?;
    let (mut back, mut read) = (Sha256::new(), 0);
    while read < len {
        let n = (len - read).min(CHUNK as u64) as usize;
        out.read_exact(&mut buf[..n]).context("read the root back")?;
        back.update(&buf[..n]);
        read += n as u64;
        progress(Step::Writing { done: len + read, total: len * 2 });
    }
    ensure!(back.finalize() == sum.finalize(), "the root reads back different from what was written");
    Ok(())
}

/// Write `rootfs.img` directly through the underlying partition file along
/// the area's verified FIEMAP extents (skipping the leading Skyward header),
/// then drop caches and verify the SHA-256 readback.
#[cfg(target_os = "android")]
pub(super) fn write_root_direct<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    root: &skyward_block::area::Area,
    dev: &File,
    len: u64,
    progress: &mut dyn FnMut(Step),
) -> Result<()> {
    use skyward_block::area::HEADER;
    let mut image = zip.by_name(ROOT).context("open rootfs.img")?;
    let mut buf = vec![0u8; CHUNK];
    let (mut sum, mut done) = (Sha256::new(), 0u64);
    while done < len {
        let n = (len - done).min(CHUNK as u64) as usize;
        image.read_exact(&mut buf[..n]).context("read rootfs.img")?;
        root.write_to_device(dev, HEADER + done, &buf[..n]).context("write the root directly")?;
        sum.update(&buf[..n]);
        done += n as u64;
        progress(Step::Writing { done, total: len * 2 });
    }
    dev.sync_all().context("sync the root")?;
    skyward_block::drop_cache(dev)?;
    let (mut back, mut read) = (Sha256::new(), 0u64);
    while read < len {
        let n = (len - read).min(CHUNK as u64) as usize;
        root.read_from_device(dev, HEADER + read, &mut buf[..n]).context("read the root back directly")?;
        back.update(&buf[..n]);
        read += n as u64;
        progress(Step::Writing { done: len + read, total: len * 2 });
    }
    ensure!(back.finalize() == sum.finalize(), "the root reads back different from what was written");
    Ok(())
}
