use std::path::Path;

use anyhow::{Context as _, Result};

/// The managed Ghostty desktop registers this copy; its crate is packaged without the browser's.
const DESKTOP_ICON: &str = "crates/mimux-infra/src/ghostty/desktop_entry/icon.svg";
const ICONS: [(&str, u16); 3] = [
    ("apple-touch-icon.png", 180),
    ("icon-192.png", 192),
    ("icon-512.png", 512),
];

pub fn exec(root: &Path) -> Result<()> {
    let pwa_dir = root.join("crates/mimux-browser/pwa");
    let source_path = root.join("crates/mimux-browser/src/app/assets/app-icon.svg");
    let source = std::fs::read(&source_path)
        .with_context(|| format!("reading canonical icon SVG at {}", source_path.display()))?;
    let tree = resvg::usvg::Tree::from_data(&source, &resvg::usvg::Options::default())
        .with_context(|| format!("parsing canonical icon SVG at {}", source_path.display()))?;
    let output_dir = pwa_dir.join("icons");
    std::fs::create_dir_all(&output_dir)
        .with_context(|| format!("creating icon output directory at {}", output_dir.display()))?;

    for (file_name, size) in ICONS {
        let mut pixmap = resvg::tiny_skia::Pixmap::new(u32::from(size), u32::from(size))
            .with_context(|| format!("allocating {size}x{size} icon pixmap"))?;
        let scale = f32::from(size) / tree.size().width();
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );

        let output_path = output_dir.join(file_name);
        pixmap
            .save_png(&output_path)
            .with_context(|| format!("writing PNG icon at {}", output_path.display()))?;
    }

    let desktop_icon_path = root.join(DESKTOP_ICON);
    std::fs::write(&desktop_icon_path, &source).with_context(|| {
        format!(
            "writing desktop entry icon at {}",
            desktop_icon_path.display()
        )
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{DESKTOP_ICON, ICONS, exec};

    const CANONICAL_SVG: &str =
        include_str!("../../../crates/mimux-browser/src/app/assets/app-icon.svg");

    #[test]
    fn fresh_icons_match_the_committed_pwa_assets() {
        let temp = tempfile::tempdir().unwrap();
        let pwa_dir = temp.path().join("crates/mimux-browser/pwa");
        let source_dir = temp.path().join("crates/mimux-browser/src/app/assets");
        std::fs::create_dir_all(&pwa_dir).unwrap();
        std::fs::create_dir_all(&source_dir).unwrap();
        std::fs::write(source_dir.join("app-icon.svg"), CANONICAL_SVG).unwrap();
        std::fs::create_dir_all(temp.path().join(DESKTOP_ICON).parent().unwrap()).unwrap();

        exec(temp.path()).unwrap();

        let generated_dir = pwa_dir.join("icons");
        let output_paths = icon_paths(temp.path());
        let expected_paths = ICONS
            .iter()
            .map(|(file_name, _)| PathBuf::from("crates/mimux-browser/pwa/icons").join(file_name))
            .collect::<Vec<_>>();
        assert_eq!(output_paths, expected_paths, "icon output paths drifted");

        let committed_dir = std::env::current_dir()
            .unwrap()
            .ancestors()
            .find(|directory| {
                directory.join("Cargo.toml").is_file() && directory.join("xtask").is_dir()
            })
            .unwrap()
            .join("crates/mimux-browser/pwa/icons");
        for (file_name, size) in ICONS {
            let generated_path = generated_dir.join(file_name);
            let committed_path = committed_dir.join(file_name);
            assert_eq!(
                png_dimensions(&generated_path),
                (u32::from(size), u32::from(size)),
                "{file_name} dimensions drifted"
            );
            assert!(
                std::fs::read(&generated_path).unwrap() == std::fs::read(&committed_path).unwrap(),
                "{file_name} differs from a fresh render"
            );
        }
    }

    #[test]
    fn desktop_entry_icon_matches_the_canonical_svg() {
        let committed =
            include_str!("../../../crates/mimux-infra/src/ghostty/desktop_entry/icon.svg");
        assert_eq!(
            committed, CANONICAL_SVG,
            "run `cargo run -p xtask -- icons`"
        );
    }

    fn icon_paths(root: &Path) -> Vec<PathBuf> {
        let icon_dir = root.join("crates/mimux-browser/pwa/icons");
        let mut paths = std::fs::read_dir(&icon_dir)
            .unwrap()
            .map(|entry| {
                entry
                    .unwrap()
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_path_buf()
            })
            .collect::<Vec<_>>();
        paths.sort();
        paths
    }

    fn png_dimensions(path: &Path) -> (u32, u32) {
        let bytes = std::fs::read(path).unwrap();
        assert!(
            bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "{} is not a PNG",
            path.display()
        );
        assert!(bytes.len() >= 24, "{} has no PNG header", path.display());
        let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        (width, height)
    }
}
