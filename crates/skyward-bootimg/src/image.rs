use abootimg_oxide::{binrw::io::Cursor, Header, HeaderV0, HeaderV0Versioned, HeaderV3};
use anyhow::{anyhow, bail, ensure, Context, Result};
use sha1::{Digest, Sha1};
use std::fs;
use std::path::Path;

const PAGE: usize = 4096;

/// A boot image with header version 3 or 4 (`boot`, `init_boot`, `recovery`)
/// split into its header, kernel and ramdisk.
pub struct BootImage {
    pub header: HeaderV3,
    pub kernel: Vec<u8>,
    pub ramdisk: Vec<u8>,
}

fn section(bytes: &[u8], at: usize, len: u32, what: &str) -> Result<Vec<u8>> {
    let end = at + len as usize;
    bytes.get(at..end).map(<[u8]>::to_vec).ok_or_else(|| anyhow!("{what} runs past the end of the image"))
}

impl BootImage {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        BootImage::parse(&bytes).with_context(|| format!("read {}", path.display()))
    }

    /// The image `bytes` hold, as a partition holds it: the image, then
    /// whatever fills the partition after it.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let header = match Header::parse(&mut Cursor::new(bytes)).context("header")? {
            Header::V3(h) => h,
            Header::V0(h) => bail!("header version {} predates the ramdisk-only layout", h.header_version()),
        };
        let kernel = section(bytes, HeaderV3::kernel_position(), header.kernel_size, "kernel")?;
        let ramdisk = section(bytes, header.ramdisk_position(), header.ramdisk_size, "ramdisk")?;
        Ok(BootImage { header, kernel, ramdisk })
    }

    /// The image with sizes taken from its parts. A version 4 header keeps its
    /// version but carries no boot signature; unlocked bootloaders do not ask
    /// for one.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut header = self.header.clone();
        header.kernel_size = u32::try_from(self.kernel.len()).context("kernel size")?;
        header.ramdisk_size = u32::try_from(self.ramdisk.len()).context("ramdisk size")?;
        header.v4_signature_size = header.v4_signature_size.map(|_| 0);
        let mut out = Vec::new();
        Header::V3(header).write(&mut out).context("write header")?;
        pad(&mut out);
        out.extend_from_slice(&self.kernel);
        pad(&mut out);
        out.extend_from_slice(&self.ramdisk);
        pad(&mut out);
        Ok(out)
    }
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().div_ceil(PAGE) * PAGE, 0);
}

fn pad_to(out: &mut Vec<u8>, page_size: usize) {
    out.resize(out.len().div_ceil(page_size) * page_size, 0);
}

/// A boot image with header version 0, 1 or 2 (used on pre-GKI devices such
/// as Lenovo TB371FC SM8250 with ACK 6.18.65), preserving physical load
/// addresses, command line, optional second stage, recovery DTBO and DTB.
#[derive(Clone)]
pub struct BootImageV2 {
    pub header: HeaderV0,
    pub kernel: Vec<u8>,
    pub ramdisk: Vec<u8>,
    pub second: Vec<u8>,
    pub recovery_dtbo: Vec<u8>,
    pub dtb: Vec<u8>,
}

impl BootImageV2 {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        BootImageV2::parse(&bytes).with_context(|| format!("read {}", path.display()))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let header = match Header::parse(&mut Cursor::new(bytes)).context("header")? {
            Header::V0(h) => h,
            Header::V3(h) => bail!("header version {} uses the v3/v4 ramdisk-only layout", h.header_version()),
        };
        ensure!(header.page_size != 0 && header.page_size.is_power_of_two(), "invalid page size {}", header.page_size);
        let kernel = section(bytes, header.kernel_position(), header.kernel_size, "kernel")?;
        let ramdisk = section(bytes, header.ramdisk_position(), header.ramdisk_size, "ramdisk")?;
        let second = section(bytes, header.second_bootloader_position(), header.second_bootloader_size, "second")?;
        let recovery_dtbo = match header.versioned {
            HeaderV0Versioned::V0 => Vec::new(),
            HeaderV0Versioned::V1 { recovery_dtbo_size, .. } | HeaderV0Versioned::V2 { recovery_dtbo_size, .. } => {
                section(bytes, header.recovery_dtbo_position(), recovery_dtbo_size, "recovery_dtbo")?
            }
        };
        let dtb = match header.versioned {
            HeaderV0Versioned::V2 { dtb_size, .. } => {
                let pos = header.dtb_position().expect("v2 header has dtb position");
                section(bytes, pos, dtb_size, "dtb")?
            }
            HeaderV0Versioned::V0 | HeaderV0Versioned::V1 { .. } => Vec::new(),
        };
        Ok(BootImageV2 { header, kernel, ramdisk, second, recovery_dtbo, dtb })
    }

    /// Return the NUL-terminated kernel command line as UTF-8 text.
    pub fn cmdline(&self) -> String {
        let end = self.header.cmdline.iter().position(|&b| b == 0).unwrap_or(self.header.cmdline.len());
        String::from_utf8_lossy(&self.header.cmdline[..end]).into_owned()
    }

    /// Replace the kernel command line. Fails if it exceeds the 1535-byte
    /// v0-v2 cmdline slot (leaving room for the trailing NUL).
    pub fn set_cmdline(&mut self, cmdline: &str) -> Result<()> {
        let bytes = cmdline.as_bytes();
        ensure!(bytes.len() < self.header.cmdline.len(), "cmdline of {} bytes exceeds v2 header limit", bytes.len());
        self.header.cmdline.fill(0);
        self.header.cmdline[..bytes.len()].copy_from_slice(bytes);
        Ok(())
    }

    /// Serialize the image with updated section sizes and recomputed AOSP
    /// SHA-1 boot id digest in `header.hash_digest`.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut header = self.header.clone();
        let page = usize::try_from(header.page_size).context("page size")?;
        ensure!(page != 0 && page.is_power_of_two(), "invalid page size {page}");
        header.kernel_size = u32::try_from(self.kernel.len()).context("kernel size")?;
        header.ramdisk_size = u32::try_from(self.ramdisk.len()).context("ramdisk size")?;
        header.second_bootloader_size = u32::try_from(self.second.len()).context("second size")?;
        match &mut header.versioned {
            HeaderV0Versioned::V0 => {
                ensure!(self.recovery_dtbo.is_empty(), "v0 header cannot carry recovery_dtbo");
                ensure!(self.dtb.is_empty(), "v0 header cannot carry dtb");
            }
            HeaderV0Versioned::V1 { recovery_dtbo_size, .. } => {
                *recovery_dtbo_size = u32::try_from(self.recovery_dtbo.len()).context("recovery_dtbo size")?;
                ensure!(self.dtb.is_empty(), "v1 header cannot carry dtb");
            }
            HeaderV0Versioned::V2 { recovery_dtbo_size, dtb_size, .. } => {
                *recovery_dtbo_size = u32::try_from(self.recovery_dtbo.len()).context("recovery_dtbo size")?;
                *dtb_size = u32::try_from(self.dtb.len()).context("dtb size")?;
            }
        }
        header.hash_digest = boot_id_sha1(&header, &self.kernel, &self.ramdisk, &self.second, &self.recovery_dtbo, &self.dtb)?;
        let mut out = Vec::new();
        Header::V0(header).write(&mut out).context("write header")?;
        pad_to(&mut out, page);
        out.extend_from_slice(&self.kernel);
        pad_to(&mut out, page);
        out.extend_from_slice(&self.ramdisk);
        pad_to(&mut out, page);
        if !self.second.is_empty() {
            out.extend_from_slice(&self.second);
            pad_to(&mut out, page);
        }
        if !self.recovery_dtbo.is_empty() {
            out.extend_from_slice(&self.recovery_dtbo);
            pad_to(&mut out, page);
        }
        if !self.dtb.is_empty() {
            out.extend_from_slice(&self.dtb);
            pad_to(&mut out, page);
        }
        Ok(out)
    }
}

fn boot_id_sha1(header: &HeaderV0, kernel: &[u8], ramdisk: &[u8], second: &[u8], recovery_dtbo: &[u8], dtb: &[u8]) -> Result<[u8; 32]> {
    let mut hasher = Sha1::new();
    let sections: &[&[u8]] = match header.versioned {
        HeaderV0Versioned::V0 => &[kernel, ramdisk, second],
        HeaderV0Versioned::V1 { .. } => &[kernel, ramdisk, second, recovery_dtbo],
        HeaderV0Versioned::V2 { .. } => &[kernel, ramdisk, second, recovery_dtbo, dtb],
    };
    for part in sections {
        hasher.update(part);
        let len = u32::try_from(part.len()).context("section exceeds u32")?;
        hasher.update(len.to_le_bytes());
    }
    let digest = hasher.finalize();
    let mut id = [0u8; 32];
    id[..20].copy_from_slice(&digest);
    Ok(id)
}

/// Either a v0-v2 boot image (with optional DTB) or a v3-v4 boot/recovery image.
pub enum AnyBootImage {
    V2(BootImageV2),
    V3(BootImage),
}

impl AnyBootImage {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        AnyBootImage::parse(&bytes).with_context(|| format!("read {}", path.display()))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        match Header::parse(&mut Cursor::new(bytes)).context("header")? {
            Header::V0(_) => Ok(AnyBootImage::V2(BootImageV2::parse(bytes)?)),
            Header::V3(_) => Ok(AnyBootImage::V3(BootImage::parse(bytes)?)),
        }
    }

    pub fn header_version(&self) -> u32 {
        match self {
            AnyBootImage::V2(img) => img.header.header_version(),
            AnyBootImage::V3(img) => img.header.header_version(),
        }
    }

    pub fn kernel(&self) -> &[u8] {
        match self {
            AnyBootImage::V2(img) => &img.kernel,
            AnyBootImage::V3(img) => &img.kernel,
        }
    }

    pub fn ramdisk(&self) -> &[u8] {
        match self {
            AnyBootImage::V2(img) => &img.ramdisk,
            AnyBootImage::V3(img) => &img.ramdisk,
        }
    }

    pub fn set_ramdisk(&mut self, ramdisk: Vec<u8>) {
        match self {
            AnyBootImage::V2(img) => img.ramdisk = ramdisk,
            AnyBootImage::V3(img) => img.ramdisk = ramdisk,
        }
    }

    pub fn set_kernel(&mut self, kernel: Vec<u8>) {
        match self {
            AnyBootImage::V2(img) => img.kernel = kernel,
            AnyBootImage::V3(img) => img.kernel = kernel,
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        match self {
            AnyBootImage::V2(img) => img.to_bytes(),
            AnyBootImage::V3(img) => img.to_bytes(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abootimg_oxide::OsVersionPatch;

    #[test]
    fn v2_round_trip_preserves_dtb_cmdline_and_updates_hash() {
        let mut cmd = Box::new([0u8; 1536]);
        let line = b"console=ttyMSM0,115200n8 androidboot.hardware=tb371fc";
        cmd[..line.len()].copy_from_slice(line);
        let header = HeaderV0 {
            kernel_size: 0,
            kernel_addr: 0x8000,
            ramdisk_size: 0,
            ramdisk_addr: 0x1000000,
            second_bootloader_size: 0,
            second_bootloader_addr: 0,
            tags_addr: 0x100,
            page_size: 4096,
            osversionpatch: OsVersionPatch(0x200001a1),
            board_name: [0; 16],
            hash_digest: [0; 32],
            cmdline: cmd,
            versioned: HeaderV0Versioned::V2 {
                recovery_dtbo_size: 0,
                recovery_dtbo_addr: 0,
                dtb_size: 0,
                dtb_addr: 0x1f00000,
            },
        };
        let mut img = BootImageV2 {
            header,
            kernel: b"fake-image-gz".to_vec(),
            ramdisk: b"fake-ramdisk-gz".to_vec(),
            second: Vec::new(),
            recovery_dtbo: Vec::new(),
            dtb: b"fake-dtb".to_vec(),
        };
        let raw = img.to_bytes().unwrap();
        let parsed = match AnyBootImage::parse(&raw).unwrap() {
            AnyBootImage::V2(v2) => v2,
            AnyBootImage::V3(_) => panic!("expected v2"),
        };
        assert_eq!(parsed.header.header_version(), 2);
        assert_eq!(parsed.kernel, b"fake-image-gz");
        assert_eq!(parsed.ramdisk, b"fake-ramdisk-gz");
        assert_eq!(parsed.dtb, b"fake-dtb");
        assert_eq!(parsed.cmdline(), "console=ttyMSM0,115200n8 androidboot.hardware=tb371fc");
        assert_ne!(parsed.header.hash_digest, [0; 32]);

        let old_id = parsed.header.hash_digest;
        img.set_cmdline("rdinit=/skyward/init-stage0.sh androidboot.hardware=tb371fc").unwrap();
        img.ramdisk = b"updated-ramdisk".to_vec();
        let raw2 = img.to_bytes().unwrap();
        let parsed2 = BootImageV2::parse(&raw2).unwrap();
        assert_eq!(parsed2.cmdline(), "rdinit=/skyward/init-stage0.sh androidboot.hardware=tb371fc");
        assert_ne!(parsed2.header.hash_digest, old_id);
        assert!(img.set_cmdline(&"a".repeat(1536)).is_err());
    }
}
