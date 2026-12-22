//! Validate a local release ZIP with the same parser the recovery uses. No writes.
use anyhow::{Context, Result, ensure};
use skyward_install::upgrade;
use std::path::PathBuf;

fn main() -> Result<()> {
    let path = PathBuf::from(std::env::args_os().nth(1).context("expected path to release ZIP")?);
    let name = path.file_name().and_then(|n| n.to_str()).context("invalid file name")?;
    let prefix = format!("skyward-v{}-tb371fc-", env!("CARGO_PKG_VERSION"));
    ensure!(name.starts_with(&prefix) && name.ends_with(".zip"), "wrong version or device");
    let image = upgrade::unzip(&path)?;
    ensure!(image.len() == 104_857_600, "wrong partition size");
    upgrade::check(&image, "tb371fc")?;
    println!("Verified {name} for tb371fc");
    Ok(())
}
