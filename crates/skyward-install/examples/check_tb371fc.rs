//! Validate a local release ZIP with the same parser the recovery uses. No writes.
use anyhow::{Context, Result, ensure};
use skyward_install::upgrade;
use std::path::PathBuf;

fn main() -> Result<()> {
    let path = PathBuf::from(std::env::args_os().nth(1).context("expected path to release ZIP")?);
    let name = path.file_name().and_then(|n| n.to_str()).context("invalid file name")?;
    let prefix = format!("skyward-v{}-tb371fc-", env!("CARGO_PKG_VERSION"));
    let revision = format!("skyward-v{}+tb371fc.", env!("CARGO_PKG_VERSION"));
    let tagged = name.strip_prefix(&revision).and_then(|s| s.split_once("-tb371fc-"))
        .is_some_and(|(build, _)| build.parse::<u32>().is_ok());
    ensure!((name.starts_with(&prefix) || tagged) && name.ends_with(".zip"), "wrong version or device");
    let image = upgrade::unzip(&path)?;
    ensure!(image.len() == 104_857_600, "wrong partition size");
    upgrade::check(&image, "tb371fc")?;
    println!("Verified {name} for tb371fc");
    Ok(())
}
