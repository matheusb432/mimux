//! Brotli and zstd encodings that replace the built client's compressible files in the server's
//! embedded directory, so it serves them without compressing at runtime or embedding them twice.

use std::{io::Cursor, path::Path};

use anyhow::{Context as _, Result};

pub(super) const BROTLI_SUFFIX: &str = ".br";
pub(super) const ZSTD_SUFFIX: &str = ".zst";

/// Text-based formats; images and fonts are already compressed.
const COMPRESSIBLE_EXTENSIONS: &[&str] = &[
    "css",
    "html",
    "js",
    "json",
    "svg",
    "tsv",
    "txt",
    "wasm",
    "webmanifest",
];

/// Browsers decode brotli windows up to 16 MiB, but the larger window saves under 0.2% on the
/// release wasm while costing the phone a larger decoder buffer.
const BROTLI_WINDOW_LOG: i32 = 22;
/// Browsers reject zstd windows above 8 MiB.
const ZSTD_WINDOW_LOG: u32 = 23;

/// Release builds compress hardest; development builds favor build time over size.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CompressionEffort {
    Release,
    Development,
}

impl CompressionEffort {
    pub(crate) fn from_trunk_arguments(arguments: &[String]) -> Self {
        if arguments.iter().any(|argument| argument == "--release") {
            Self::Release
        } else {
            Self::Development
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Development => "development",
        }
    }

    const fn brotli_quality(self) -> i32 {
        match self {
            Self::Release => 11,
            Self::Development => 4,
        }
    }

    const fn zstd_level(self) -> i32 {
        match self {
            Self::Release => 19,
            Self::Development => 3,
        }
    }
}

pub(super) fn recorded_effort(record: &Path) -> Option<CompressionEffort> {
    let recorded = std::fs::read_to_string(record).ok()?;
    [CompressionEffort::Release, CompressionEffort::Development]
        .into_iter()
        .find(|effort| effort.name() == recorded.trim())
}

pub(super) fn record_effort(record: &Path, effort: CompressionEffort) -> Result<()> {
    if let Some(parent) = record.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(record, effort.name()).with_context(|| format!("writing {}", record.display()))
}

/// Forgets the effort while encodings are rewritten, so an interrupted build reuses none of them.
pub(super) fn clear_recorded_effort(record: &Path) -> Result<()> {
    match std::fs::remove_file(record) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("removing {}", record.display()))
        }
        _ => Ok(()),
    }
}

pub(super) fn is_compressible(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| COMPRESSIBLE_EXTENSIONS.contains(&extension))
}

pub(super) struct Encodings {
    pub(super) brotli: Vec<u8>,
    pub(super) zstd: Vec<u8>,
}

pub(super) fn encode(contents: &[u8], effort: CompressionEffort) -> Result<Encodings> {
    let (brotli, zstd) = std::thread::scope(|scope| {
        let brotli = scope.spawn(|| encode_brotli(contents, effort));
        let zstd = encode_zstd(contents, effort);
        (
            brotli
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            zstd,
        )
    });
    Ok(Encodings {
        brotli: brotli?,
        zstd: zstd?,
    })
}

/// Whether an embedded zstd file already holds these contents, so the build keeps both encodings.
pub(super) fn zstd_holds(encoded: &[u8], contents: &[u8]) -> bool {
    zstd::decode_all(encoded).is_ok_and(|decoded| decoded == contents)
}

fn encode_brotli(contents: &[u8], effort: CompressionEffort) -> Result<Vec<u8>> {
    let params = brotli::enc::BrotliEncoderParams {
        quality: effort.brotli_quality(),
        lgwin: BROTLI_WINDOW_LOG,
        size_hint: contents.len(),
        ..Default::default()
    };
    let mut encoded = Vec::new();
    brotli::BrotliCompress(&mut Cursor::new(contents), &mut encoded, &params)
        .context("brotli compression")?;
    Ok(encoded)
}

fn encode_zstd(contents: &[u8], effort: CompressionEffort) -> Result<Vec<u8>> {
    let mut compressor =
        zstd::bulk::Compressor::new(effort.zstd_level()).context("creating a zstd compressor")?;
    compressor
        .set_parameter(zstd::zstd_safe::CParameter::WindowLog(ZSTD_WINDOW_LOG))
        .context("limiting the zstd window")?;
    compressor.compress(contents).context("zstd compression")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_encodings_round_trip() {
        let contents = "body { color: red; }\n".repeat(200);
        let encodings = encode(contents.as_bytes(), CompressionEffort::Development).unwrap();

        let mut brotli_decoded = Vec::new();
        brotli::BrotliDecompress(&mut Cursor::new(&encodings.brotli), &mut brotli_decoded).unwrap();
        assert_eq!(brotli_decoded, contents.as_bytes());
        assert!(zstd_holds(&encodings.zstd, contents.as_bytes()));
        assert!(!zstd_holds(&encodings.zstd, b"other"));
        assert!(encodings.brotli.len() < contents.len() && encodings.zstd.len() < contents.len());
    }

    #[test]
    fn release_zstd_frames_fit_the_browser_window_limit() {
        let block: Vec<u8> = (0..(1_u32 << 14))
            .flat_map(|index| (index.wrapping_mul(2_654_435_761) >> 16).to_le_bytes())
            .collect();
        let contents = block.repeat(192);
        assert!(contents.len() > 1 << ZSTD_WINDOW_LOG);
        let encoded = encode_zstd(&contents, CompressionEffort::Release).unwrap();

        let mut decompressor = zstd::bulk::Decompressor::new().unwrap();
        decompressor
            .set_parameter(zstd::zstd_safe::DParameter::WindowLogMax(ZSTD_WINDOW_LOG))
            .unwrap();
        assert_eq!(
            decompressor.decompress(&encoded, contents.len()).unwrap(),
            contents
        );
    }

    #[test]
    fn only_text_formats_are_compressible() {
        for path in [
            "index.html",
            "app_bg.wasm",
            "xterm/xterm.js",
            "manifest.webmanifest",
        ] {
            assert!(is_compressible(Path::new(path)), "{path}");
        }
        for path in ["fonts/inter.woff2", "icons/icon-192.png", "xterm/LICENSE"] {
            assert!(!is_compressible(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn effort_follows_the_trunk_profile() {
        assert_eq!(
            CompressionEffort::from_trunk_arguments(&["--release".to_owned()]),
            CompressionEffort::Release
        );
        assert_eq!(
            CompressionEffort::from_trunk_arguments(&[]),
            CompressionEffort::Development
        );
    }
}
