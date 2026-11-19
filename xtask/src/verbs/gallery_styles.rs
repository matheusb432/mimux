//! The component gallery's copy of holt-book's stylesheet, which its page links from `target/css`.
//!
//! holt-book's build script writes the same copy, but a compiler cache that replays build scripts,
//! as kache does, skips that write, so the gallery takes the stylesheet from the package itself.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use cargo_metadata::{CargoOpt, MetadataCommand};

const HOLT_BOOK_PACKAGE: &str = "holt-book";

pub fn exec(root: &Path) -> Result<()> {
    let metadata = MetadataCommand::new()
        .manifest_path(root.join("Cargo.toml"))
        .features(CargoOpt::AllFeatures)
        .exec()
        .context("reading the workspace's Cargo metadata")?;
    let package = metadata
        .packages
        .iter()
        .find(|package| package.name.as_str() == HOLT_BOOK_PACKAGE)
        .ok_or_else(|| anyhow!("the workspace resolves no {HOLT_BOOK_PACKAGE} package"))?;
    let package_directory = package
        .manifest_path
        .parent()
        .ok_or_else(|| anyhow!("{} has no parent directory", package.manifest_path))?;
    let input = package_directory.join("assets/holt-book.css");
    let stylesheet = std::fs::read(&input).with_context(|| format!("reading {input}"))?;
    let output_directory = root.join("target/css/holt-book");
    std::fs::create_dir_all(&output_directory)
        .with_context(|| format!("creating {}", output_directory.display()))?;
    let output = output_directory.join("holt-book.css");
    let unchanged = match std::fs::read(&output) {
        Ok(previous) => previous == stylesheet,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", output.display()));
        }
    };
    if !unchanged {
        std::fs::write(&output, stylesheet)
            .with_context(|| format!("writing {}", output.display()))?;
    }
    println!("Copied {input} -> {}", output.display());
    Ok(())
}
