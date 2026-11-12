//! Artifact locations and the per-fixture comparison report.

use std::{
    ffi::OsStr,
    fmt, fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use mimux_gui::custom_shaders::{TranslatedShaders, load_custom_shaders};
use serde::Serialize;

use crate::{
    appearance::{Appearance, reference_key},
    compare::{Comparison, DiffMetrics, Tolerance, compare},
    fixture::{Fixture, FixtureName},
    ghostty::GHOSTTY_VERSION,
    image::RgbaImage,
    offscreen::{OffscreenScene, fixture_frame, render_offscreen},
};

/// The oracle's ignored artifact directory, normally `.artifacts/terminal-oracle`.
#[derive(Clone, Debug)]
pub struct Artifacts(PathBuf);

impl Artifacts {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self(root)
    }

    /// Ghostty's cached capture of a fixture under one configuration.
    #[must_use]
    pub fn reference(&self, fixture: &Fixture, appearance: &Appearance) -> PathBuf {
        self.0
            .join(format!("ghostty-{GHOSTTY_VERSION}"))
            .join(format!(
                "{}-{}.png",
                fixture.name,
                reference_key(fixture, appearance)
            ))
    }

    fn comparison(&self, name: &FixtureName, kind: &str) -> PathBuf {
        self.0.join("compare").join(format!("{name}.{kind}.png"))
    }

    #[must_use]
    pub fn report(&self) -> PathBuf {
        self.0.join("compare").join("report.json")
    }
}

/// One fixture's result.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum Outcome {
    Passed {
        metrics: DiffMetrics,
    },
    Failed {
        metrics: DiffMetrics,
    },
    SizeMismatch {
        reference: (u32, u32),
        mimux: (u32, u32),
    },
    /// No Ghostty capture matches this fixture's configuration; `just oracle references`
    /// creates it.
    ReferenceMissing {
        reference: PathBuf,
    },
}

impl Outcome {
    #[must_use]
    pub fn passed(&self) -> bool {
        matches!(self, Self::Passed { .. })
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let metrics = |formatter: &mut fmt::Formatter<'_>, verdict: &str, metrics: &DiffMetrics| {
            write!(
                formatter,
                "{verdict}: {} of {} pixels differ ({:.4}%), max channel delta {}",
                metrics.differing_pixels,
                metrics.pixels,
                metrics.differing_pixel_fraction() * 100.0,
                metrics.channel_delta_max
            )
        };
        match self {
            Self::Passed { metrics: values } => metrics(formatter, "pass", values),
            Self::Failed { metrics: values } => metrics(formatter, "FAIL", values),
            Self::SizeMismatch { reference, mimux } => write!(
                formatter,
                "FAIL: Mimux drew {}x{}, Ghostty {}x{}",
                mimux.0, mimux.1, reference.0, reference.1
            ),
            Self::ReferenceMissing { reference } => write!(
                formatter,
                "missing reference {}; run `just oracle references`",
                reference.display()
            ),
        }
    }
}

#[derive(Serialize)]
struct ReportEntry<'a> {
    fixture: &'a str,
    expect: &'a str,
    tolerance: Tolerance,
    reference: PathBuf,
    #[serde(flatten)]
    outcome: &'a Outcome,
}

/// Renders a fixture through the engine and the offscreen renderer and compares it with its
/// Ghostty reference, writing the Mimux image and the diff beside the report.
pub fn compare_fixture(
    artifacts: &Artifacts,
    fixture: &Fixture,
    appearance: &Appearance,
) -> Result<Outcome> {
    let reference_path = artifacts.reference(fixture, appearance);
    let frame = fixture_frame(fixture, appearance)?;
    let shaders = load_custom_shaders(
        &appearance.config.custom_shaders,
        |path| fixture_shader(fixture, path),
        &TranslatedShaders::default(),
    );
    for problem in &shaders.problems {
        eprintln!("{}: {problem}", fixture.name);
    }
    let scene = OffscreenScene {
        config: &appearance.config,
        layout: appearance.layout,
        frame: &frame,
        focused: true,
        custom_shaders: &shaders.shaders,
    };
    let mimux = render_offscreen(&scene).context("rendering the Mimux side offscreen")?;
    mimux.write_png(&artifacts.comparison(&fixture.name, "mimux"))?;
    if !reference_path.exists() {
        return Ok(Outcome::ReferenceMissing {
            reference: reference_path,
        });
    }
    let reference = RgbaImage::read_png(&reference_path)?;
    Ok(match compare(&reference, &mimux, fixture.tolerance) {
        Comparison::SizeMismatch {
            reference,
            candidate,
        } => Outcome::SizeMismatch {
            reference,
            mimux: candidate,
        },
        Comparison::Compared { metrics, diff } => {
            diff.write_png(&artifacts.comparison(&fixture.name, "diff"))?;
            if metrics.passes(fixture.tolerance) {
                Outcome::Passed { metrics }
            } else {
                Outcome::Failed { metrics }
            }
        }
    })
}

/// The source of the fixture shader `path` names, which Ghostty reads beside the configuration.
fn fixture_shader(fixture: &Fixture, path: &Path) -> io::Result<Vec<u8>> {
    fixture
        .shaders
        .iter()
        .find(|shader| path.file_name() == Some(OsStr::new(&shader.file_name)))
        .map(|shader| shader.source.clone())
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
}

/// Writes the outcomes as JSON for later tooling.
pub fn write_report(
    artifacts: &Artifacts,
    results: &[(&Fixture, &Appearance, Outcome)],
) -> Result<PathBuf> {
    let entries: Vec<_> = results
        .iter()
        .map(|(fixture, appearance, outcome)| ReportEntry {
            fixture: fixture.name.as_str(),
            expect: &fixture.expect,
            tolerance: fixture.tolerance,
            reference: artifacts.reference(fixture, appearance),
            outcome,
        })
        .collect();
    let path = artifacts.report();
    write_json(&path, &entries)?;
    Ok(path)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;
    }
    let text = serde_json::to_string_pretty(value)?;
    fs::write(path, text + "\n").with_context(|| format!("writing {}", path.display()))
}
