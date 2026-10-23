//! The window's font grid and cell builder, which build every tab's cells. Both hold `FreeType`
//! and shaping state, so they stay on the GTK thread, where Ghostty 1.3.1 also sizes its fonts.

use mimux_gui::terminal_cells::{CursorView, rebuild_cells};
use mimux_models::ghostty::config::GhosttyConfig;
use mimux_terminal_engine::{CellPixelSize, RenderFrame};
use mimux_terminal_renderer::{
    cells::{CellBuilder, CellSettings, Preedit, TerminalCells},
    font::{ContentScale, FontGrid, FontGridConfig, FontSize},
    opengl::{CellFrame, SurfaceGeometry},
    shape::{FontFeature, Shaper},
};

use crate::terminal_config::{MeasureCellError, MeasuredCell};

pub(crate) struct TerminalFont {
    grid: FontGrid,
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
        let features: Vec<_> = config
            .font_features
            .iter()
            .copied()
            .map(FontFeature::from)
            .collect();
        Ok(Self {
            grid,
            builder: CellBuilder::new(
                CellSettings::from_ghostty_config(config),
                Shaper::new(&features),
            ),
            points: config.font_size.points(),
            scale,
            font_size: grid_config.size,
            cell: measured.cell,
        })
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

    /// What drawing `cells`, last rebuilt with this font, on `surface` reads.
    pub(crate) fn cell_frame<'a>(
        &'a self,
        cells: &'a TerminalCells,
        surface: SurfaceGeometry,
    ) -> CellFrame<'a> {
        CellFrame {
            cells,
            grid: &self.grid,
            settings: self.builder.settings(),
            surface,
        }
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
}
