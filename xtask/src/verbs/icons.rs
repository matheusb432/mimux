use std::path::Path;

use anyhow::{Context as _, Result};

const ICONS: [(&str, u16); 3] = [
    ("apple-touch-icon.png", 180),
    ("icon-192.png", 192),
    ("icon-512.png", 512),
];

pub fn exec(root: &Path) -> Result<()> {
    let pwa_dir = root.join("crates/frontend/mimux-client/pwa");
    let source_path = root.join("crates/frontend/mimux-client/src/app/assets/app-icon.svg");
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

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{ICONS, exec};

    const CANONICAL_SVG: &str =
        include_str!("../../../crates/frontend/mimux-client/src/app/assets/app-icon.svg");

    #[test]
    fn fresh_icons_match_the_committed_pwa_assets() {
        let temp = tempfile::tempdir().expect("creating temporary repository root");
        let pwa_dir = temp.path().join("crates/frontend/mimux-client/pwa");
        let source_dir = temp
            .path()
            .join("crates/frontend/mimux-client/src/app/assets");
        std::fs::create_dir_all(&pwa_dir).expect("creating temporary PWA directory");
        std::fs::create_dir_all(&source_dir).expect("creating temporary app assets directory");
        std::fs::write(source_dir.join("app-icon.svg"), CANONICAL_SVG)
            .expect("writing temporary canonical SVG");

        exec(temp.path()).expect("rendering temporary PWA icons");

        let generated_dir = pwa_dir.join("icons");
        let output_paths = icon_paths(temp.path());
        let expected_paths = ICONS
            .iter()
            .map(|(file_name, _)| {
                PathBuf::from("crates/frontend/mimux-client/pwa/icons").join(file_name)
            })
            .collect::<Vec<_>>();
        assert_eq!(output_paths, expected_paths, "icon output paths drifted");

        let committed_dir = std::env::current_dir()
            .expect("resolving the current directory failed")
            .ancestors()
            .find(|directory| {
                directory.join("Cargo.toml").is_file() && directory.join("xtask").is_dir()
            })
            .expect("resolving the workspace root failed")
            .join("crates/frontend/mimux-client/pwa/icons");
        for (file_name, size) in ICONS {
            let generated_path = generated_dir.join(file_name);
            let committed_path = committed_dir.join(file_name);
            assert_eq!(
                png_dimensions(&generated_path),
                (u32::from(size), u32::from(size)),
                "{file_name} dimensions drifted"
            );
            assert!(
                std::fs::read(&generated_path).expect("reading freshly rendered icon")
                    == std::fs::read(&committed_path).expect("reading committed icon"),
                "{file_name} differs from a fresh render"
            );
        }
    }

    fn icon_paths(root: &Path) -> Vec<PathBuf> {
        let icon_dir = root.join("crates/frontend/mimux-client/pwa/icons");
        let mut paths = std::fs::read_dir(&icon_dir)
            .expect("reading generated icon directory")
            .map(|entry| {
                entry
                    .expect("reading generated icon entry")
                    .path()
                    .strip_prefix(root)
                    .expect("generated icon is under the temporary repository root")
                    .to_path_buf()
            })
            .collect::<Vec<_>>();
        paths.sort();
        paths
    }

    fn png_dimensions(path: &Path) -> (u32, u32) {
        let bytes = std::fs::read(path).expect("reading PNG icon");
        assert!(
            bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "{} is not a PNG",
            path.display()
        );
        assert!(bytes.len() >= 24, "{} has no PNG header", path.display());
        let width = u32::from_be_bytes(bytes[16..20].try_into().expect("reading PNG width"));
        let height = u32::from_be_bytes(bytes[20..24].try_into().expect("reading PNG height"));
        (width, height)
    }
}
