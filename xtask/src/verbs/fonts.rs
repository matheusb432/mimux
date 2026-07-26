//! `update-fonts` — regenerate the embedded terminal webfont CSS
//! (`crates/frontend/client/maple-mono.css`).
//!
//! Single source of truth for the terminal's Maple Mono faces: each weight is subset to the
//! console codepoint ranges, woff2-encoded, and base64-embedded so the phone PWA needs no font
//! CDN (SSH-0024). Forwarded by `just update`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};

/// Codepoint ranges kept in the subset (console/UI glyphs, box-drawing, ligature forms).
const UNICODES: &str = "U+0020-007E,U+00A0-00FF,U+2000-206F,U+2190-21FF,U+2212,U+2500-25FF,U+2600-26FF,U+2713-2717,U+FB00-FB06";

/// Provenance + do-not-edit header prepended to the generated stylesheet.
const HEADER: &str = "\
/* Maple Mono — the terminal's mono (loom CFG-0099/0132: true-mono,
   upright italics). Regular (400) + Medium (500) faces, subset to the console
   codepoint ranges, woff2-encoded, then base64-embedded so the phone PWA needs
   no font CDN (SSH-0024). The terminal renders at 500 (xterm fontWeight) — 400
   reads too thin (SSH-0033).
   GENERATED — do not edit by hand. Regenerate: `just update`
   (xtask `update-fonts`; sources ~/.local/share/fonts/dotfiles/*.ttf). */
";

/// One embedded `@font-face`: a single Maple Mono weight sourced from a loom TTF.
struct Face {
    family: &'static str,
    style: &'static str,
    weight: u16,
    /// TTF basename under the font source dir (the upright-italic "Normal" build, CFG-0099/0132).
    ttf: &'static str,
}

/// The faces embedded for the terminal: Regular (400) + Medium (500, SSH-0033).
const FACES: &[Face] = &[
    Face {
        family: "Maple Mono",
        style: "normal",
        weight: 400,
        ttf: "MapleMonoNormal-Regular.ttf",
    },
    Face {
        family: "Maple Mono",
        style: "normal",
        weight: 500,
        ttf: "MapleMonoNormal-Medium.ttf",
    },
];

/// Render one `@font-face` rule with the woff2 payload inlined as base64.
fn face_block(face: &Face, woff2_b64: &str) -> String {
    format!(
        "@font-face{{font-family:'{}';font-style:{};font-weight:{};font-display:swap;\
         src:url(data:font/woff2;base64,{woff2_b64}) format('woff2')}}",
        face.family, face.style, face.weight
    )
}

/// Assemble the stylesheet: provenance header + one rule per face.
///
/// `subset(face) -> raw woff2 bytes` is injected so assembly + error paths are testable
/// without spawning `pyftsubset` (see `subset_with_uvx` for the production seam).
fn build_css(faces: &[Face], subset: &dyn Fn(&Face) -> Result<Vec<u8>>) -> Result<String> {
    let mut css = String::from(HEADER);
    for face in faces {
        let woff2 = subset(face)
            .with_context(|| format!("subsetting {} (weight {})", face.ttf, face.weight))?;
        css.push_str(&face_block(face, &STANDARD.encode(&woff2)));
        css.push('\n');
    }
    Ok(css)
}

/// Subset one TTF to a woff2 byte payload via `pyftsubset` (fonttools, fetched on demand by uvx).
fn subset_with_uvx(src_dir: &Path, face: &Face) -> Result<Vec<u8>> {
    let ttf = src_dir.join(face.ttf);
    if !ttf.is_file() {
        bail!(
            "font source not found: {} — provision Maple Mono via loom",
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
            face.ttf,
            status.code().unwrap_or(-1)
        );
    }
    std::fs::read(out.path()).with_context(|| format!("reading subset woff2 for {}", face.ttf))
}

/// Resolve the font source dir: `SAPP_FONT_SRC_DIR`, else
/// `$HOME/.local/share/fonts/dotfiles`.
fn font_src_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("SAPP_FONT_SRC_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::var("HOME").context("HOME not set; cannot locate the font source dir")?;
    Ok(PathBuf::from(home).join(".local/share/fonts/dotfiles"))
}

/// Top-level verb: regenerate `crates/frontend/client/maple-mono.css` from the source TTFs.
pub fn exec(root: &Path) -> Result<()> {
    if which::which("uvx").is_err() {
        bail!(
            "uvx not found — install uv (https://docs.astral.sh/uv/); it fetches fonttools on demand"
        );
    }
    let src_dir = font_src_dir()?;
    let css = build_css(FACES, &|face| subset_with_uvx(&src_dir, face))?;
    let out = root.join("crates/frontend/client/maple-mono.css");
    std::fs::write(&out, &css).with_context(|| format!("writing {}", out.display()))?;
    println!(
        "Regenerated {} ({} faces, {} bytes)",
        out.display(),
        FACES.len(),
        css.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_block_inlines_weight_and_base64() {
        let face = Face {
            family: "Maple Mono",
            style: "normal",
            weight: 500,
            ttf: "x.ttf",
        };
        let block = face_block(&face, "QUJD");
        assert!(block.starts_with("@font-face{"));
        assert!(block.ends_with('}'));
        assert!(block.contains("font-family:'Maple Mono'"));
        assert!(block.contains("font-weight:500"));
        assert!(block.contains("base64,QUJD) format('woff2')"));
    }

    #[test]
    fn build_css_embeds_every_face_weight() {
        // Inject deterministic bytes per face — no uvx, no network.
        let css = build_css(FACES, &|f| {
            Ok(format!("woff2-for-{}", f.weight).into_bytes())
        })
        .expect("assembly with injected bytes must succeed");
        assert!(
            css.contains("GENERATED"),
            "must carry the do-not-edit marker"
        );
        assert!(css.contains("font-weight:400"));
        assert!(css.contains("font-weight:500"));
        assert!(
            css.contains(&STANDARD.encode("woff2-for-500")),
            "medium woff2 payload must be embedded"
        );
        assert_eq!(css.matches("@font-face{").count(), FACES.len());
    }

    #[test]
    fn build_css_propagates_subset_error_with_face_context() {
        let err = build_css(FACES, &|_| bail!("boom")).expect_err("must surface subsetter failure");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("subsetting"),
            "must add face context; got: {msg}"
        );
        assert!(msg.contains("boom"), "must preserve the cause; got: {msg}");
    }

    #[test]
    fn terminal_faces_cover_400_and_500() {
        let weights: Vec<u16> = FACES.iter().map(|f| f.weight).collect();
        assert!(weights.contains(&400), "Regular face must stay embedded");
        assert!(
            weights.contains(&500),
            "Medium face (SSH-0033) must be embedded"
        );
    }
}
