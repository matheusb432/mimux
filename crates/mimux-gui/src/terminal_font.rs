//! The window's font grid and cell builder, which build every tab's cells. Both hold `FreeType`
//! and shaping state, so they stay on the GTK thread, where Ghostty 1.3.1 also sizes its fonts.

use mimux_gui::terminal_cells::{CursorView, rebuild_cells};
use mimux_models::ghostty::config::GhosttyConfig;
use mimux_terminal_engine::{CellPixelSize, RenderFrame};
use mimux_terminal_renderer::{
    cells::{CellBuilder, CellSettings, Preedit, TerminalCells},
    font::{ContentScale, FontGrid, FontGridConfig, FontSize},
    opengl::{CellFrame, GLASS_PANES_MAX, GlassPane, GlassStrip, SurfaceGeometry},
    shape::{FontFeature, Shaper},
};

use crate::terminal_config::{MeasureCellError, MeasuredCell};

pub(crate) struct TerminalFont {
    grid: FontGrid,
    /// What `grid` opened its faces for, at the size it opened them.
    grid_config: FontGridConfig,
    features: Vec<FontFeature>,
    builder: CellBuilder,
    /// `font-size` in points.
    points: f32,
    scale: ContentScale,
    /// The size last asked for, so a size whose measurement failed is not retried until the
    /// resolution changes again.
    font_size: FontSize,
    cell: CellPixelSize,
}

impl TerminalFont {
    /// Opens the configured fonts for surfaces at `scale`.
    pub(crate) fn new(
        config: &GhosttyConfig,
        scale: ContentScale,
    ) -> Result<Self, MeasureCellError> {
        let grid_config = FontGridConfig::from_ghostty_config(config, scale)?;
        let mut grid = FontGrid::new(&grid_config)?;
        let measured = MeasuredCell::from_grid(&mut grid)?;
        let features = font_features(config);
        Ok(Self {
            grid,
            builder: CellBuilder::new(
                CellSettings::from_ghostty_config(config),
                Shaper::new(&features),
            ),
            features,
            points: config.font_size.points(),
            scale,
            font_size: grid_config.size,
            grid_config,
            cell: measured.cell,
        })
    }

    /// Takes a reloaded `config` at the current scale, sized to `adjusted_points` when a binding
    /// chose the size. Only a configuration that chooses other faces opens them anew, which
    /// re-renders every glyph; otherwise the open faces take the configured size, features, and
    /// cell settings. A failure leaves the font as it was.
    pub(crate) fn reconfigure(
        &mut self,
        config: &GhosttyConfig,
        adjusted_points: Option<f32>,
    ) -> Result<(), MeasureCellError> {
        let grid_config = FontGridConfig::from_ghostty_config(config, self.scale)?;
        if !opens_same_faces(&self.grid_config, &grid_config) {
            let mut font = Self::new(config, self.scale)?;
            if let Some(points) = adjusted_points {
                font.set_points(points);
            }
            *self = font;
            return Ok(());
        }
        let features = font_features(config);
        if features != self.features {
            self.builder.set_shaper(Shaper::new(&features));
            self.features = features;
        }
        let settings = CellSettings::from_ghostty_config(config);
        if settings != *self.builder.settings() {
            self.builder.set_settings(settings);
        }
        self.set_points(adjusted_points.unwrap_or_else(|| config.font_size.points()));
        Ok(())
    }

    pub(crate) const fn cell(&self) -> CellPixelSize {
        self.cell
    }

    pub(crate) const fn scale(&self) -> ContentScale {
        self.scale
    }

    /// The font size in points.
    pub(crate) const fn points(&self) -> f32 {
        self.points
    }

    /// Sizes the font for surfaces at `scale`. When that changes the font's resolution, the grid
    /// measures its cell anew and clears its atlases, as Ghostty does on the GTK thread when a
    /// surface's content scale changes; a failure keeps the previous cell.
    pub(crate) fn set_scale(&mut self, scale: ContentScale) {
        self.scale = scale;
        self.resize();
    }

    /// Sizes the font to `points` at the current scale, as a font size binding asks.
    pub(crate) fn set_points(&mut self, points: f32) {
        self.points = points;
        self.resize();
    }

    fn resize(&mut self) {
        let scale = self.scale;
        let font_size = match scale.font_size(self.points) {
            Ok(font_size) => font_size,
            Err(error) => {
                eprintln!(
                    "the terminal font has no size of {} points at scale {}: {error}",
                    self.points,
                    scale.get()
                );
                return;
            }
        };
        if std::mem::replace(&mut self.font_size, font_size) == font_size {
            return;
        }
        let measured = self
            .grid
            .set_size(font_size)
            .map_err(MeasureCellError::from)
            .and_then(|()| MeasuredCell::from_grid(&mut self.grid));
        match measured {
            Ok(measured) => {
                measured.log();
                self.cell = measured.cell;
            }
            Err(error) => eprintln!(
                "measuring the terminal font at {} DPI failed, keeping the {}x{} pixel cell: {error}",
                font_size.vertical_dpi(),
                self.cell.width(),
                self.cell.height(),
            ),
        }
    }

    /// Rebuilds the rows of `frame` damaged since its damage was last cleared, with `preedit`
    /// at the cursor; see [`rebuild_cells`].
    pub(crate) fn rebuild(
        &mut self,
        cells: &mut TerminalCells,
        frame: &RenderFrame,
        view: CursorView,
        preedit: Option<&Preedit>,
    ) {
        cells.set_preedit(preedit);
        rebuild_cells(cells, &mut self.builder, &mut self.grid, frame, view);
    }

    /// What drawing `cells`, last rebuilt with this font, on `surface` with the glass strip `glass`
    /// and the glass panes `glass_panes` reads.
    pub(crate) fn cell_frame<'a>(
        &'a self,
        cells: &'a TerminalCells,
        surface: SurfaceGeometry,
        glass: Option<GlassStrip>,
        glass_panes: [Option<GlassPane>; GLASS_PANES_MAX],
    ) -> CellFrame<'a> {
        CellFrame {
            cells,
            grid: &self.grid,
            settings: self.builder.settings(),
            surface,
            glass,
            glass_panes,
        }
    }
}

fn font_features(config: &GhosttyConfig) -> Vec<FontFeature> {
    config
        .font_features
        .iter()
        .copied()
        .map(FontFeature::from)
        .collect()
}

/// Whether a grid that opened faces for `opened` serves `wanted` once resized: the two differ at
/// most in size.
fn opens_same_faces(opened: &FontGridConfig, wanted: &FontGridConfig) -> bool {
    *opened
        == FontGridConfig {
            size: opened.size,
            ..wanted.clone()
        }
}

#[cfg(test)]
mod tests {
    use mimux_terminal_renderer::font::AtlasKind;

    use super::*;

    #[test]
    fn the_grid_resizes_only_when_the_resolution_changes() {
        let mut font = match TerminalFont::new(&GhosttyConfig::default(), ContentScale::UNSCALED) {
            Ok(font) => font,
            Err(error) => {
                eprintln!("skipping: no font for the terminal: {error}");
                return;
            }
        };
        let unscaled = font.cell();

        font.set_scale(ContentScale::new(2.0).unwrap());
        assert_eq!(font.grid.size(), FontSize::new(12.0, 192, 192).unwrap());
        assert!(font.cell().height() > unscaled.height());
        // 2.001 truncates to the same 192 DPI font, so the grid keeps its glyphs.
        let generation = font.grid.atlas_generation(AtlasKind::Grayscale);
        font.set_scale(ContentScale::new(2.001).unwrap());
        assert_eq!(font.grid.atlas_generation(AtlasKind::Grayscale), generation);
        assert_eq!(font.scale().get(), 2.001);

        font.set_scale(ContentScale::UNSCALED);
        assert_eq!(font.cell(), unscaled);

        font.set_points(24.0);
        assert_eq!(font.grid.size(), FontSize::new(24.0, 96, 96).unwrap());
        assert!(font.cell().height() > unscaled.height());
    }

    fn config(text: &str) -> GhosttyConfig {
        let file = std::path::PathBuf::from("/invented/config");
        let sources = mimux_wire::ghostty::config::GhosttyConfigSources {
            default_files: vec![file.clone()],
            ..Default::default()
        };
        let load = mimux_wire::ghostty::config::load(&sources, |path| {
            assert_eq!(path, file);
            Ok(text.to_owned())
        });
        assert!(load.diagnostics.is_empty(), "{:?}", load.diagnostics);
        load.config
    }

    #[test]
    fn a_reloaded_configuration_opens_faces_anew_only_when_it_chooses_other_ones() {
        let scale = ContentScale::new(2.0).unwrap();
        let mut font = match TerminalFont::new(&config(""), scale) {
            Ok(font) => font,
            Err(error) => {
                eprintln!("skipping: no font for the terminal: {error}");
                return;
            }
        };
        let opened = font.grid.id();

        let restyled = config("font-size = 14\ncursor-color = #ff8800\n");
        font.reconfigure(&restyled, None).unwrap();
        assert_eq!(font.grid.id(), opened);
        assert_eq!(font.grid.size(), FontSize::new(14.0, 192, 192).unwrap());
        assert_eq!(
            *font.builder.settings(),
            CellSettings::from_ghostty_config(&restyled)
        );

        font.reconfigure(&restyled, Some(20.0)).unwrap();
        assert_eq!(font.grid.id(), opened);
        assert_eq!(font.grid.size(), FontSize::new(20.0, 192, 192).unwrap());

        let other_faces = config("font-family = Invented Mono\nfont-size = 14\n");
        font.reconfigure(&other_faces, Some(20.0)).unwrap();
        assert_ne!(font.grid.id(), opened);
        assert_eq!(font.scale().get(), 2.0);
        assert_eq!(font.grid.size(), FontSize::new(20.0, 192, 192).unwrap());
    }
}
