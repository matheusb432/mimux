use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};

const FONT_SOURCE_DIRECTORY_VARIABLE: &str = "MIMUX_FONT_SRC_DIR";

const UNICODES: &str = "U+0020-007E,U+00A0-00FF,U+2000-206F,U+2190-21FF,U+2212,U+2500-25FF,U+2600-26FF,U+2713-2717,U+FB00-FB06";

const HEADER: &str = "\
/* Maple Mono Regular (400), Medium (500), and Bold (700), subset to console
   codepoint ranges as source-owned WOFF2 assets.
   GENERATED - regenerate with `just frontend update-fonts`. */
";

#[derive(Debug)]
struct Face {
    family: &'static str,
    style: &'static str,
    weight: u16,
    source_file_name: &'static str,
    asset_file_name: &'static str,
}

const FACES: &[Face] = &[
    Face {
        family: "Maple Mono",
        style: "normal",
        weight: 400,
        source_file_name: "MapleMonoNormal-Regular.ttf",
        asset_file_name: "maple-mono-regular.woff2",
    },
    Face {
        family: "Maple Mono",
        style: "normal",
        weight: 500,
        source_file_name: "MapleMonoNormal-Medium.ttf",
        asset_file_name: "maple-mono-medium.woff2",
    },
    Face {
        family: "Maple Mono",
        style: "normal",
        weight: 700,
        source_file_name: "MapleMonoNormal-Bold.ttf",
        asset_file_name: "maple-mono-bold.woff2",
    },
];

#[derive(Debug)]
struct GeneratedFontAsset<'face> {
    face: &'face Face,
    woff2_bytes: Vec<u8>,
}

fn face_block(face: &Face) -> String {
    format!(
        "@font-face{{font-family:'{}';font-style:{};font-weight:{};font-display:swap;\
         src:url('/fonts/{}') format('woff2')}}",
        face.family, face.style, face.weight, face.asset_file_name
    )
}

fn build_css(faces: &[Face]) -> String {
    let mut css = String::from(HEADER);
    for face in faces {
        css.push_str(&face_block(face));
        css.push('\n');
    }
    css
}

fn build_assets<'face>(
    faces: &'face [Face],
    subset: &dyn Fn(&Face) -> Result<Vec<u8>>,
) -> Result<Vec<GeneratedFontAsset<'face>>> {
    faces
        .iter()
        .map(|face| {
            let woff2 = subset(face).with_context(|| {
                format!(
                    "subsetting {} (weight {})",
                    face.source_file_name, face.weight
                )
            })?;
            if !woff2.starts_with(b"wOF2") {
                bail!(
                    "subsetting {} (weight {}) did not produce WOFF2",
                    face.source_file_name,
                    face.weight
                );
            }
            Ok(GeneratedFontAsset {
                face,
                woff2_bytes: woff2,
            })
        })
        .collect()
}

fn subset_with_uvx(src_dir: &Path, face: &Face) -> Result<Vec<u8>> {
    let ttf = src_dir.join(face.source_file_name);
    if !ttf.is_file() {
        bail!(
            "font source not found: {}; {FONT_SOURCE_DIRECTORY_VARIABLE} names the folder holding \
             Maple Mono's TTF files",
            ttf.display()
        );
    }
    let out = tempfile::Builder::new()
        .prefix("maple-")
        .suffix(".woff2")
        .tempfile()
        .context("creating temp woff2")?;
    let status = std::process::Command::new("uvx")
        .args(["--from", "fonttools[woff]", "pyftsubset"])
        .arg(&ttf)
        .arg(format!("--unicodes={UNICODES}"))
        .arg("--layout-features=*")
        .arg("--flavor=woff2")
        .arg(format!("--output-file={}", out.path().display()))
        .status()
        .context("running uvx pyftsubset (is uv installed?)")?;
    if !status.success() {
        bail!(
            "pyftsubset failed for {} (exit {})",
            face.source_file_name,
            status.code().unwrap_or(-1)
        );
    }
    std::fs::read(out.path())
        .with_context(|| format!("reading subset woff2 for {}", face.source_file_name))
}

fn font_source_directory(variable: Option<OsString>) -> Result<PathBuf> {
    match variable {
        Some(directory) if !directory.is_empty() => Ok(PathBuf::from(directory)),
        _ => {
            let file_names = FACES
                .iter()
                .map(|face| face.source_file_name)
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "set {FONT_SOURCE_DIRECTORY_VARIABLE} to the folder holding Maple Mono's \
                 {file_names} from https://github.com/subframe7536/maple-font"
            )
        }
    }
}

pub fn exec(root: &Path) -> Result<()> {
    if which::which("uvx").is_err() {
        bail!(
            "uvx not found - install uv (https://docs.astral.sh/uv/); it fetches fonttools on demand"
        );
    }
    let source_directory = font_source_directory(std::env::var_os(FONT_SOURCE_DIRECTORY_VARIABLE))?;
    let assets = build_assets(FACES, &|face| subset_with_uvx(&source_directory, face))?;
    let client_dir = root.join("crates/mimux-browser/src/app");
    let asset_dir = client_dir.join("assets/fonts");
    std::fs::create_dir_all(&asset_dir)
        .with_context(|| format!("creating {}", asset_dir.display()))?;
    for generated in &assets {
        let out = asset_dir.join(generated.face.asset_file_name);
        std::fs::write(&out, &generated.woff2_bytes)
            .with_context(|| format!("writing {}", out.display()))?;
    }

    let css = build_css(FACES);
    let stylesheet = client_dir.join("styles/maple-mono.css");
    std::fs::write(&stylesheet, &css)
        .with_context(|| format!("writing {}", stylesheet.display()))?;
    println!(
        "Regenerated {} and {} WOFF2 assets",
        stylesheet.display(),
        assets.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_block_references_the_client_asset() {
        let face = Face {
            family: "Maple Mono",
            style: "normal",
            weight: 500,
            source_file_name: "x.ttf",
            asset_file_name: "maple-mono-medium.woff2",
        };
        let block = face_block(&face);
        assert!(block.starts_with("@font-face{"));
        assert!(block.ends_with('}'));
        assert!(block.contains("font-family:'Maple Mono'"));
        assert!(block.contains("font-weight:500"));
        assert!(block.contains("url('/fonts/maple-mono-medium.woff2') format('woff2')"));
        assert!(!block.contains("data:"));
    }

    #[test]
    fn build_css_references_every_face_weight() {
        let css = build_css(FACES);
        assert!(
            css.contains("GENERATED"),
            "must carry the do-not-edit marker"
        );
        assert!(css.contains("font-weight:400"));
        assert!(css.contains("font-weight:500"));
        assert!(css.contains("font-weight:700"));
        assert!(css.contains("/fonts/maple-mono-regular.woff2"));
        assert!(css.contains("/fonts/maple-mono-medium.woff2"));
        assert!(css.contains("/fonts/maple-mono-bold.woff2"));
        assert_eq!(css.matches("@font-face{").count(), FACES.len());
    }

    #[test]
    fn build_assets_propagates_subset_error_with_face_context() {
        let err = build_assets(FACES, &|_| bail!("boom")).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("subsetting"),
            "must add face context; got: {msg}"
        );
        assert!(msg.contains("boom"), "must preserve the cause; got: {msg}");
    }

    #[test]
    fn build_assets_rejects_non_woff2_output() {
        let err = build_assets(FACES, &|_| Ok(b"not-a-font".to_vec())).unwrap_err();
        assert!(
            err.to_string().contains("did not produce WOFF2"),
            "must identify invalid subset output; got: {err:#}"
        );
    }

    #[test]
    fn the_font_source_directory_is_the_one_the_variable_names() {
        assert_eq!(
            font_source_directory(Some(OsString::from("/fonts/maple"))).unwrap(),
            PathBuf::from("/fonts/maple")
        );
    }

    #[test]
    fn a_missing_or_empty_font_source_variable_names_the_variable_and_the_files() {
        for variable in [None, Some(OsString::new())] {
            let message = font_source_directory(variable).unwrap_err().to_string();
            assert!(
                message.contains(FONT_SOURCE_DIRECTORY_VARIABLE),
                "{message}"
            );
            assert!(message.contains("MapleMonoNormal-Bold.ttf"), "{message}");
        }
    }

    #[test]
    fn terminal_faces_cover_every_configured_weight() {
        let weights: Vec<u16> = FACES.iter().map(|f| f.weight).collect();
        assert!(weights.contains(&400), "Regular face must stay embedded");
        assert!(weights.contains(&500), "Medium face must be embedded");
        assert!(weights.contains(&700), "Bold face must be embedded");
    }
}
