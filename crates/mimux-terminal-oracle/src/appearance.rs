//! The configuration both renderers read and the surface layout it implies.

use std::{
    fmt::Write as _,
    io,
    num::NonZeroU32,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, ensure};
use mimux_models::ghostty::config::GhosttyConfig;
use mimux_terminal_engine::{CellPixelSize, GridSize, Padding, SurfaceLayout};
use mimux_terminal_renderer::font::{FontGrid, FontGridConfig, FontSize};
use mimux_wire::ghostty::config::{GhosttyConfigSources, load};
use sha2::{Digest as _, Sha256};

use crate::fixture::{Fixture, Manifest};

/// Ghostty and the oracle both run at X11's default resolution.
pub const DPI: u16 = 96;

/// Changes whenever the capture procedure changes what a reference image holds, so cached
/// references from an older procedure stop matching.
const CAPTURE_REVISION: &str = "ghostty-capture-3";

/// One fixture's shared configuration file, decoded the way Mimux reads it.
#[derive(Clone, Debug)]
pub struct Appearance {
    /// The configuration file text both renderers read.
    pub text: String,
    pub config: GhosttyConfig,
    pub layout: SurfaceLayout,
}

impl Appearance {
    /// Writes the manifest's and the fixture's appearance lines, then a `custom-shader` line for
    /// each of the fixture's shaders, into one configuration and decodes it; every line must be
    /// one Mimux applies. The shader paths are relative, so they name files beside the
    /// configuration.
    pub fn for_fixture(manifest: &Manifest, fixture: &Fixture) -> Result<Self> {
        let lines: Vec<String> = fixture
            .appearance
            .iter()
            .cloned()
            .chain(
                fixture
                    .shaders
                    .iter()
                    .map(|shader| format!("custom-shader = {}", shader.file_name)),
            )
            .collect();
        Self::new(manifest, fixture.grid, &lines)
            .with_context(|| format!("fixture `{}`", fixture.name))
    }

    /// Writes the manifest's appearance lines and then `lines` into one configuration for a
    /// `grid` surface and decodes it; every line must be one Mimux applies.
    pub fn new(manifest: &Manifest, grid: GridSize, lines: &[String]) -> Result<Self> {
        let text = appearance_text(manifest, lines);
        let config = decode(&text)?;
        let cell = cell_size(&config)?;
        let layout = SurfaceLayout {
            grid,
            cell,
            padding: Padding {
                top: padding_pixels(config.window_padding_y.start_points),
                right: padding_pixels(config.window_padding_x.end_points),
                bottom: padding_pixels(config.window_padding_y.end_points),
                left: padding_pixels(config.window_padding_x.start_points),
            },
        };
        Ok(Self {
            text,
            config,
            layout,
        })
    }

    /// The surface size in physical pixels: the grid plus padding.
    #[must_use]
    pub fn surface_size(&self) -> (u32, u32) {
        surface_size(self.layout)
    }
}

#[must_use]
pub fn surface_size(layout: SurfaceLayout) -> (u32, u32) {
    let width = u32::from(layout.grid.columns()) * layout.cell.width()
        + layout.padding.left
        + layout.padding.right;
    let height = u32::from(layout.grid.rows()) * layout.cell.height()
        + layout.padding.top
        + layout.padding.bottom;
    (width, height)
}

fn appearance_text(manifest: &Manifest, lines: &[String]) -> String {
    let mut text = format!(
        "font-family = {}\nfont-size = {}\n",
        manifest.font_family, manifest.font_size_points
    );
    for line in manifest.appearance.iter().chain(lines) {
        text.push_str(line);
        text.push('\n');
    }
    text
}

fn decode(text: &str) -> Result<GhosttyConfig> {
    let file = PathBuf::from("/oracle/appearance.conf");
    let sources = GhosttyConfigSources {
        default_files: vec![file.clone()],
        ..GhosttyConfigSources::default()
    };
    let load = load(&sources, |path: &Path| {
        if path == file {
            Ok(text.to_owned())
        } else {
            Err(io::Error::from(io::ErrorKind::NotFound))
        }
    });
    ensure!(
        load.diagnostics.is_empty(),
        "Mimux does not apply every appearance line: {}",
        load.diagnostics
            .iter()
            .map(|diagnostic| format!("{:?}", diagnostic.problem))
            .collect::<Vec<_>>()
            .join("; ")
    );
    Ok(load.config)
}

/// Ghostty converts padding from points at the display resolution and truncates to pixels.
#[must_use]
pub fn padding_pixels(points: u32) -> u32 {
    points * u32::from(DPI) / 72
}

/// Measures the configured regular font, which Ghostty's cell size also comes from.
fn cell_size(config: &GhosttyConfig) -> Result<CellPixelSize> {
    let size = FontSize::new(config.font_size.points(), DPI, DPI)
        .context("the configured font size is invalid")?;
    let mut grid_config = FontGridConfig::new(size);
    grid_config.regular.families = config
        .font_family
        .regular
        .iter()
        .map(|family| family.as_ref().to_owned())
        .collect();
    let grid = FontGrid::new(&grid_config).context("loading the configured font")?;
    let metrics = grid.metrics();
    Ok(CellPixelSize::new(
        NonZeroU32::new(metrics.cell_width).context("the font has no cell width")?,
        NonZeroU32::new(metrics.cell_height).context("the font has no cell height")?,
    ))
}

/// Ghostty-only settings that size and isolate the window around the shared appearance.
///
/// `include` is the shared appearance file and `command` the program the surface runs.
#[must_use]
pub fn ghostty_window_config(grid: GridSize, include: &Path, command: &Path) -> String {
    format!(
        "window-width = {columns}\n\
         window-height = {rows}\n\
         window-decoration = none\n\
         gtk-titlebar = false\n\
         scrollbar = never\n\
         window-padding-balance = false\n\
         shell-integration = none\n\
         resize-overlay = never\n\
         confirm-close-surface = false\n\
         gtk-single-instance = false\n\
         quit-after-last-window-closed = true\n\
         app-notifications = false\n\
         desktop-notifications = false\n\
         command = direct:{command}\n\
         config-file = {include}\n",
        columns = grid.columns(),
        rows = grid.rows(),
        command = command.display(),
        include = include.display(),
    )
}

/// Names a reference image: the capture procedure, both configurations, the stream, the
/// selection, and the shaders, so changing any of them captures a new reference.
#[must_use]
pub fn reference_key(fixture: &Fixture, appearance: &Appearance) -> String {
    let mut hasher = Sha256::new();
    let window_config = ghostty_window_config(
        fixture.grid,
        Path::new("/fixture/appearance.conf"),
        Path::new("/fixture/show"),
    );
    let selection = format!("{:?}", fixture.selection);
    let parts = [
        CAPTURE_REVISION.as_bytes(),
        appearance.text.as_bytes(),
        window_config.as_bytes(),
        selection.as_bytes(),
        &fixture.stream,
    ]
    .into_iter()
    .chain(
        fixture
            .shaders
            .iter()
            .map(|shader| shader.source.as_slice()),
    );
    for part in parts {
        hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(part);
    }
    hasher
        .finalize()
        .iter()
        .take(8)
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_truncates_points_at_96_dpi() {
        assert_eq!(padding_pixels(2), 2);
        assert_eq!(padding_pixels(3), 4);
        assert_eq!(padding_pixels(4), 5);
        assert_eq!(padding_pixels(12), 16);
    }

    #[test]
    fn decoding_rejects_lines_mimux_does_not_apply() {
        assert!(decode("background = 101418\n").is_ok());
        assert!(decode("window-width = 80\n").is_err());
    }
}
