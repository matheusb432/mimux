//! The fixture manifest and its VT streams.

use std::{
    collections::HashSet,
    fmt, fs,
    num::NonZeroU16,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_terminal_engine::{GridSize, ViewportPosition};
use serde::Deserialize;

use crate::compare::Tolerance;

/// The checked-in fixtures beside this crate.
#[must_use]
pub fn default_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

const MANIFEST_FILE: &str = "manifest.toml";
/// Bounds one fixture stream, so a mistaken file cannot flood either renderer.
const STREAM_BYTES_MAX: u64 = 256 * 1024;
/// Bounds one fixture shader, like the streams.
const SHADER_BYTES_MAX: u64 = 64 * 1024;
const SHADER_EXTENSION: &str = ".glsl";

/// Every fixture and the configuration they share.
#[derive(Clone, Debug)]
pub struct Manifest {
    pub font_family: String,
    pub font_size_points: f32,
    /// Ghostty configuration lines every fixture applies after the font.
    pub appearance: Vec<String>,
    pub fixtures: Vec<Fixture>,
}

#[derive(Clone, Debug)]
pub struct Fixture {
    pub name: FixtureName,
    pub grid: GridSize,
    /// What both renderers must show.
    pub expect: String,
    /// Ghostty configuration lines applied after the manifest's.
    pub appearance: Vec<String>,
    /// Custom shaders both renderers run, in order, after the appearance lines.
    pub shaders: Vec<FixtureShader>,
    pub selection: Option<SelectionDrag>,
    pub tolerance: Tolerance,
    pub stream: Vec<u8>,
}

/// A shader file beside the manifest, which both renderers read under its own name beside the
/// appearance configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixtureShader {
    /// A file name of lowercase ASCII letters, digits, and hyphens ending in `.glsl`.
    pub file_name: String,
    pub source: Vec<u8>,
}

/// A fixture name of lowercase ASCII letters, digits, and hyphens, usable as a file stem.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FixtureName(String);

impl FixtureName {
    pub fn try_new(name: String) -> Result<Self> {
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "fixture name `{name}` must be lowercase letters, digits, and hyphens"
        );
        Ok(Self(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FixtureName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A linear selection made by dragging from the start cell to the end cell, both inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionDrag {
    pub start: ViewportPosition,
    pub end: ViewportPosition,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    font_family: String,
    font_size: f32,
    appearance: Vec<String>,
    tolerance: ToleranceFile,
    fixtures: Vec<FixtureFile>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToleranceFile {
    pixel_channel_delta_max: u8,
    differing_pixel_fraction_max: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureFile {
    name: String,
    grid: String,
    expect: String,
    #[serde(default)]
    appearance: Vec<String>,
    #[serde(default)]
    shaders: Vec<String>,
    selection: Option<SelectionFile>,
    tolerance: Option<ToleranceFile>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionFile {
    start: [u16; 2],
    end: [u16; 2],
}

impl Manifest {
    /// Loads `manifest.toml` and every fixture stream from `directory`.
    pub fn load(directory: &Path) -> Result<Self> {
        let path = directory.join(MANIFEST_FILE);
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let file: ManifestFile =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        ensure!(
            file.font_size.is_finite() && file.font_size > 0.0,
            "font_size must be a positive number of points"
        );
        let tolerance = tolerance(file.tolerance)?;
        let mut names = HashSet::new();
        let mut fixtures = Vec::with_capacity(file.fixtures.len());
        for entry in file.fixtures {
            let fixture = Fixture::load(directory, entry, tolerance)?;
            ensure!(
                names.insert(fixture.name.clone()),
                "fixture `{}` appears twice",
                fixture.name
            );
            fixtures.push(fixture);
        }
        ensure!(!fixtures.is_empty(), "the manifest lists no fixtures");
        Ok(Self {
            font_family: file.font_family,
            font_size_points: file.font_size,
            appearance: file.appearance,
            fixtures,
        })
    }

    /// The fixtures `names` select, in manifest order; every fixture when `names` is empty.
    pub fn select(&self, names: &[String]) -> Result<Vec<&Fixture>> {
        if let Some(unknown) = names
            .iter()
            .find(|name| !self.fixtures.iter().any(|fixture| fixture.name.0 == **name))
        {
            bail!("no fixture is named `{unknown}`");
        }
        Ok(self
            .fixtures
            .iter()
            .filter(|fixture| names.is_empty() || names.contains(&fixture.name.0))
            .collect())
    }
}

impl Fixture {
    fn load(directory: &Path, entry: FixtureFile, default_tolerance: Tolerance) -> Result<Self> {
        let name = FixtureName::try_new(entry.name)?;
        let context = || format!("fixture `{name}`");
        let grid = parse_grid(&entry.grid).with_context(context)?;
        let selection = entry
            .selection
            .map(|selection| {
                let drag = SelectionDrag {
                    start: position(selection.start),
                    end: position(selection.end),
                };
                ensure!(
                    [drag.start, drag.end].iter().all(|position| {
                        position.column < grid.columns() && position.row < grid.rows()
                    }),
                    "the selection leaves the {}x{} grid",
                    grid.columns(),
                    grid.rows()
                );
                Ok(drag)
            })
            .transpose()
            .with_context(context)?;
        let tolerance = entry
            .tolerance
            .map_or(Ok(default_tolerance), tolerance)
            .with_context(context)?;
        let path = directory.join(format!("{name}.vt"));
        let size = fs::metadata(&path)
            .with_context(|| format!("reading {}", path.display()))?
            .len();
        ensure!(
            size <= STREAM_BYTES_MAX,
            "{} exceeds {STREAM_BYTES_MAX} bytes",
            path.display()
        );
        let source =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let stream =
            decode_stream(&source).with_context(|| format!("decoding {}", path.display()))?;
        let shaders = entry
            .shaders
            .into_iter()
            .map(|file_name| FixtureShader::load(directory, file_name))
            .collect::<Result<_>>()
            .with_context(context)?;
        Ok(Self {
            name,
            grid,
            expect: entry.expect,
            appearance: entry.appearance,
            shaders,
            selection,
            tolerance,
            stream,
        })
    }
}

impl FixtureShader {
    fn load(directory: &Path, file_name: String) -> Result<Self> {
        let stem = file_name.strip_suffix(SHADER_EXTENSION).unwrap_or_default();
        ensure!(
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "shader `{file_name}` must be lowercase letters, digits, and hyphens ending in \
             `{SHADER_EXTENSION}`"
        );
        let path = directory.join(&file_name);
        let size = fs::metadata(&path)
            .with_context(|| format!("reading {}", path.display()))?
            .len();
        ensure!(
            size <= SHADER_BYTES_MAX,
            "{} exceeds {SHADER_BYTES_MAX} bytes",
            path.display()
        );
        let source = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Self { file_name, source })
    }
}

fn position([column, row]: [u16; 2]) -> ViewportPosition {
    ViewportPosition { column, row }
}

fn tolerance(file: ToleranceFile) -> Result<Tolerance> {
    ensure!(
        (0.0..=1.0).contains(&file.differing_pixel_fraction_max),
        "differing_pixel_fraction_max must be between 0 and 1"
    );
    Ok(Tolerance {
        pixel_channel_delta_max: file.pixel_channel_delta_max,
        differing_pixel_fraction_max: file.differing_pixel_fraction_max,
    })
}

/// Parses `COLUMNSxROWS`, such as `80x24`.
fn parse_grid(text: &str) -> Result<GridSize> {
    let (columns, rows) = text
        .split_once('x')
        .with_context(|| format!("grid `{text}` must be COLUMNSxROWS"))?;
    let parse = |value: &str| {
        value
            .parse::<NonZeroU16>()
            .with_context(|| format!("grid `{text}` needs positive cell counts"))
    };
    Ok(GridSize::new(parse(columns)?, parse(rows)?))
}

/// Decodes the fixture escape notation described in the crate documentation.
pub fn decode_stream(source: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(source.len());
    let mut characters = source.chars();
    while let Some(character) = characters.next() {
        match character {
            '\n' => {}
            '\\' => decode_escape(&mut characters, &mut bytes)?,
            other => push_char(&mut bytes, other),
        }
    }
    Ok(bytes)
}

fn decode_escape(characters: &mut std::str::Chars<'_>, bytes: &mut Vec<u8>) -> Result<()> {
    match characters.next() {
        Some('e') => bytes.push(0x1b),
        Some('a') => bytes.push(0x07),
        Some('r') => bytes.push(b'\r'),
        Some('n') => bytes.push(b'\n'),
        Some('t') => bytes.push(b'\t'),
        Some('\\') => bytes.push(b'\\'),
        Some('x') => {
            let digits: String = characters.by_ref().take(2).collect();
            ensure!(digits.len() == 2, "`\\x` needs two hexadecimal digits");
            bytes.push(
                u8::from_str_radix(&digits, 16)
                    .with_context(|| format!("`\\x{digits}` is not hexadecimal"))?,
            );
        }
        Some('u') => {
            ensure!(
                characters.next() == Some('{'),
                "`\\u` must be followed by `{{`"
            );
            let digits: String = characters.by_ref().take_while(|&c| c != '}').collect();
            let character = u32::from_str_radix(&digits, 16)
                .ok()
                .and_then(char::from_u32)
                .with_context(|| format!("`\\u{{{digits}}}` is not a Unicode scalar value"))?;
            push_char(bytes, character);
        }
        Some(other) => bail!("unknown escape `\\{other}`"),
        None => bail!("the stream ends inside an escape"),
    }
    Ok(())
}

fn push_char(bytes: &mut Vec<u8>, character: char) {
    let mut buffer = [0; 4];
    bytes.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_ignores_source_line_breaks_and_expands_escapes() {
        let stream = decode_stream("\\e[1mA\\e[m\\r\\n\nB\\\\\\x07\\u{1F600}é\\t").unwrap();
        assert_eq!(
            stream,
            [
                b"\x1b[1mA\x1b[m\r\nB\\\x07".as_slice(),
                "\u{1F600}é\t".as_bytes()
            ]
            .concat()
        );
    }

    #[test]
    fn decoding_rejects_malformed_escapes() {
        for source in ["\\q", "\\", "\\x1", "\\xzz", "\\u{110000}", "\\u1"] {
            assert!(decode_stream(source).is_err(), "{source}");
        }
    }

    #[test]
    fn grids_parse_columns_by_rows() {
        let grid = parse_grid("80x24").unwrap();
        assert_eq!((grid.columns(), grid.rows()), (80, 24));
        for text in ["80", "0x24", "80x", "x24", "80x24x1"] {
            assert!(parse_grid(text).is_err(), "{text}");
        }
    }

    #[test]
    fn fixture_shaders_are_glsl_files_beside_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("tint-2.glsl"), "void mainImage() {}").unwrap();
        let shader = FixtureShader::load(directory.path(), "tint-2.glsl".to_owned()).unwrap();
        assert_eq!(shader.source, b"void mainImage() {}");
        for name in [
            "../tint.glsl",
            "Tint.glsl",
            "tint.frag",
            ".glsl",
            "missing.glsl",
        ] {
            assert!(
                FixtureShader::load(directory.path(), name.to_owned()).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn every_checked_in_fixture_loads() {
        let manifest = Manifest::load(&default_directory()).unwrap();
        assert!(
            manifest
                .fixtures
                .iter()
                .any(|fixture| fixture.shaders.len() > 1)
        );
    }
}
