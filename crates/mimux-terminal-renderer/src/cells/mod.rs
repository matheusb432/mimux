//! CPU-side terminal cells: per-cell background colors and the glyph, decoration, and cursor
//! instances the GPU renderer draws.
//!
//! Ported from `rebuildCells`, `rebuildRow`, and the decoration, glyph, and cursor helpers of
//! Ghostty 1.4.0's `src/renderer/generic.zig`, with `src/renderer/cell.zig`'s `Contents` and
//! `src/renderer/cursor.zig` (see `LICENSE-GHOSTTY`), and [`Preedit`] text an input method is
//! composing. Links, search highlights, the password lock cursor, and kitty images are not drawn.
//!
//! # Ownership
//!
//! A window keeps one [`FontGrid`] and one [`CellBuilder`] on the thread that renders; each
//! tab keeps its own [`TerminalCells`], which holds no GPU resources and can be dropped
//! whenever the tab retires. Rebuild the shown tab before every draw: another tab's rebuild may
//! have refilled the shared atlases, and a rebuild notices a changed grid, atlas, or settings
//! and then covers every row, while one without damaged rows only redraws the cursor.

mod preedit;
mod row;
mod screen;
mod settings;
#[cfg(test)]
mod tests;

use std::{
    num::NonZeroU32,
    sync::atomic::{AtomicU64, Ordering},
};

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};
pub use preedit::{Preedit, PreeditCell};
pub use screen::{
    CellColor, CellPosition, CursorShape, RowInput, ScreenColors, ScreenCursor, ScreenState,
    SgrAttributes, SgrStyle, UnderlineStyle,
};
pub use settings::{AlphaBlending, CellSettings, PaddingColor};

use crate::{
    font::{AtlasKind, FontGrid, FontGridId},
    images::TerminalImages,
    shadertoy::uniforms::{CursorGlyph, ShaderScreen},
    shape::Shaper,
};

/// Hands out identities for [`TerminalCells`] and revisions for [`CellBuilder`] settings.
static NEXT_IDENTITY: AtomicU64 = AtomicU64::new(1);

fn next_identity() -> u64 {
    NEXT_IDENTITY.fetch_add(1, Ordering::Relaxed)
}

/// One instance of the text pass: a glyph, decoration, or cursor quad.
///
/// The layout matches Ghostty's `CellText` and the `cell_text` vertex shader's attributes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Pod, Zeroable)]
pub(crate) struct CellText {
    pub(crate) glyph_position: [u32; 2],
    pub(crate) glyph_size: [u32; 2],
    pub(crate) bearings: [i16; 2],
    pub(crate) grid_position: [u16; 2],
    pub(crate) color: [u8; 4],
    pub(crate) atlas: u8,
    pub(crate) flags: u8,
    pub(crate) padding: [u8; 2],
}

const _: () = assert!(size_of::<CellText>() == 32);

impl CellText {
    pub(crate) const ATLAS_GRAYSCALE: u8 = 0;
    pub(crate) const ATLAS_COLOR: u8 = 1;
    pub(crate) const NO_MIN_CONTRAST: u8 = 1;
    pub(crate) const IS_CURSOR_GLYPH: u8 = 2;
}

/// One cell's background: straight RGB and an alpha byte; zero alpha shows the surface color.
pub(crate) type CellBackground = [u8; 4];

bitflags! {
    /// Directions in which edge cells' backgrounds fill the padding.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub(crate) struct PaddingExtend: u32 {
        const LEFT = 1;
        const RIGHT = 1 << 1;
        const UP = 1 << 2;
        const DOWN = 1 << 3;
    }
}

/// Cursor values the shaders read: the block cursor's cell and the text color inside it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CursorUniforms {
    pub(crate) position: [u16; 2],
    pub(crate) color: [u8; 4],
    pub(crate) wide: bool,
}

impl CursorUniforms {
    const HIDDEN: Self = Self {
        position: [u16::MAX, u16::MAX],
        color: [0; 4],
        wide: false,
    };
}

/// Window-level state for building cells: the shaper, the settings, and scratch buffers.
pub struct CellBuilder {
    settings_revision: u64,
    settings: CellSettings,
    shaper: Shaper,
    row: RowInput,
    glyphs: Vec<row::RowGlyph>,
    replaced: ReplacedCells,
}

impl CellBuilder {
    /// Builds with `shaper`, which carries the configured font features.
    #[must_use]
    pub fn new(settings: CellSettings, shaper: Shaper) -> Self {
        Self {
            settings_revision: next_identity(),
            settings,
            shaper,
            row: RowInput::default(),
            glyphs: Vec::new(),
            replaced: ReplacedCells::default(),
        }
    }

    /// The current settings.
    #[must_use]
    pub fn settings(&self) -> &CellSettings {
        &self.settings
    }

    /// Replaces the settings; every tab's next rebuild covers all its rows.
    pub fn set_settings(&mut self, settings: CellSettings) {
        self.settings = settings;
        self.settings_revision = next_identity();
    }

    /// Replaces the shaper, such as after the font features or faces changed; every tab's next
    /// rebuild covers all its rows.
    pub fn set_shaper(&mut self, shaper: Shaper) {
        self.shaper = shaper;
        self.settings_revision = next_identity();
    }
}

/// What the cells were last built against; any change invalidates every row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct BuildInputs {
    grid: FontGridId,
    atlas_generations: [u64; 2],
    settings_revision: u64,
}

impl BuildInputs {
    fn new(grid: &FontGrid, builder: &CellBuilder) -> Self {
        Self {
            grid: grid.id(),
            atlas_generations: [
                grid.atlas_generation(AtlasKind::Grayscale),
                grid.atlas_generation(AtlasKind::Color),
            ],
            settings_revision: builder.settings_revision,
        }
    }
}

/// A copy of the cells a partial rebuild is about to replace, which tells whether it changed what
/// the GPU holds: programs redraw rows with the text they already show, and the composition's row
/// and the cursor redraw on every rebuild.
#[derive(Debug, Default)]
struct ReplacedCells {
    rows: Vec<u16>,
    backgrounds: Vec<CellBackground>,
    foregrounds: Vec<CellText>,
}

impl ReplacedCells {
    fn capture(&mut self, cells: &TerminalCells, rows: &[u16]) {
        self.rows.clear();
        self.rows
            .extend(rows.iter().filter(|y| **y < cells.rows).copied());
        self.backgrounds.clear();
        self.foregrounds.clear();
        for &y in &self.rows {
            self.backgrounds.extend_from_slice(cells.row_backgrounds(y));
        }
        for list in rebuilt_foreground_lists(&self.rows, cells) {
            self.foregrounds.extend_from_slice(list);
        }
    }

    fn matches(&self, cells: &TerminalCells) -> bool {
        self.rows
            .iter()
            .flat_map(|&y| cells.row_backgrounds(y))
            .eq(&self.backgrounds)
            && rebuilt_foreground_lists(&self.rows, cells)
                .flatten()
                .eq(&self.foregrounds)
    }
}

/// The lists of `rows` and both cursor lists; every instance names its cell, so concatenating them
/// cannot hide a change.
fn rebuilt_foreground_lists<'a>(
    rows: &'a [u16],
    cells: &'a TerminalCells,
) -> impl Iterator<Item = &'a Vec<CellText>> {
    let last = cells.foregrounds.len().saturating_sub(1);
    rows.iter()
        .map(|&y| usize::from(y) + 1)
        .chain([0, last])
        .filter_map(|list| cells.foregrounds.get(list))
}

/// How much one [`TerminalCells::rebuild`] call rebuilt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RebuildSummary {
    /// Rows rebuilt, counting a row once per pass.
    pub rows_rebuilt: usize,
    /// Whether every row was rebuilt.
    pub full: bool,
}

/// One tab's cells, rebuilt row by row as its screen changes.
#[derive(Debug)]
pub struct TerminalCells {
    display_cell: Option<[NonZeroU32; 2]>,
    identity: u64,
    /// Advances whenever the cells or images a draw uploads changed.
    revision: u64,
    columns: u16,
    rows: u16,
    backgrounds: Vec<CellBackground>,
    /// `rows + 2` lists: the block cursor, one list per row, then any other cursor shape, so
    /// a block cursor draws beneath the text and the other shapes above it.
    foregrounds: Vec<Vec<CellText>>,
    cursor: CursorUniforms,
    background: [u8; 4],
    padding_extend: PaddingExtend,
    built_with: Option<BuildInputs>,
    /// Composing text to draw at the cursor.
    preedit: Option<Preedit>,
    /// Whether the preedit changed since the last rebuild, which then covers every row.
    preedit_changed: bool,
    /// The row the last rebuild drew the preedit on.
    preedit_row: Option<u16>,
    /// What custom shaders read from the screen, as of the last rebuild that found it changed.
    shader_screen: Option<ShaderScreen>,
    /// Counts the rebuilds that found the screen changed, Ghostty's dirty terminal state.
    shader_screen_revision: u64,
    focused: bool,
    images: TerminalImages,
}

impl Default for TerminalCells {
    fn default() -> Self {
        Self::new()
    }
}

/// A full rebuild that a filling atlas invalidates is retried once against the cleared atlas.
const REBUILD_ATTEMPTS_MAX: usize = 2;

impl TerminalCells {
    /// Empty cells; the first rebuild fills every row.
    #[must_use]
    pub fn new() -> Self {
        Self::from_identity(next_identity())
    }

    /// Drops a hidden tab's CPU frame, including its input settings and image references.
    /// The tab keeps its image texture ownership. Supply the inputs again on the next
    /// rebuild, which fills the whole screen even without damage.
    pub fn discard_frame(&mut self) {
        *self = Self {
            revision: self.revision + 1,
            shader_screen_revision: self.shader_screen_revision,
            ..Self::from_identity(self.identity)
        };
    }

    fn from_identity(identity: u64) -> Self {
        Self {
            display_cell: None,
            identity,
            revision: 0,
            columns: 0,
            rows: 0,
            backgrounds: Vec::new(),
            foregrounds: vec![Vec::new(), Vec::new()],
            cursor: CursorUniforms::HIDDEN,
            background: [0; 4],
            padding_extend: PaddingExtend::empty(),
            built_with: None,
            preedit: None,
            preedit_changed: false,
            preedit_row: None,
            shader_screen: None,
            shader_screen_revision: 0,
            focused: false,
            images: TerminalImages::default(),
        }
    }

    /// Draw this tab at a shared grid's physical cell width and height, or the font's
    /// native cell when the surface sets its own size.
    pub fn set_display_cell(&mut self, size: Option<[NonZeroU32; 2]>) {
        self.display_cell = size;
    }

    pub(crate) fn display_cell(&self) -> Option<[u32; 2]> {
        self.display_cell.map(|size| size.map(NonZeroU32::get))
    }

    /// Draws `images` from the next frame on.
    pub fn set_images(&mut self, images: TerminalImages) {
        if !self.images.draws_like(&images) {
            self.revision += 1;
        }
        self.images = images;
    }

    /// Sets the text an input method is composing, drawn at the cursor from the next rebuild on
    /// in place of the cursor; `None` ends the composition.
    pub fn set_preedit(&mut self, preedit: Option<&Preedit>) {
        if self.preedit.as_ref() != preedit {
            self.preedit = preedit.cloned();
            self.preedit_changed = true;
        }
    }

    /// Rebuilds `damaged_rows`, or every row when the grid size, the font grid, its atlases, or
    /// the builder's settings changed or `screen` is fully damaged, then the cursor.
    ///
    /// `fill_row` writes row `y`'s cells into the given empty input. Glyphs that fail to render
    /// are logged and skipped, as Ghostty does.
    pub fn rebuild(
        &mut self,
        builder: &mut CellBuilder,
        grid: &mut FontGrid,
        screen: &ScreenState<'_>,
        damaged_rows: impl IntoIterator<Item = u16>,
        mut fill_row: impl FnMut(u16, &mut RowInput),
    ) -> RebuildSummary {
        if self.columns != screen.columns || self.rows != screen.rows {
            self.resize(screen.columns, screen.rows);
        }
        let mut full = screen.fully_damaged
            || self.preedit_changed
            || self.built_with != Some(BuildInputs::new(grid, builder));
        let mut damaged_rows = Some(damaged_rows.into_iter());
        let mut replaced = std::mem::take(&mut builder.replaced);
        let mut rows_rebuilt = 0;
        let mut full_passes = 0;
        for _ in 0..REBUILD_ATTEMPTS_MAX {
            let inputs = BuildInputs::new(grid, builder);
            let preedit_row = self
                .preedit
                .as_ref()
                .and(screen.cursor.position)
                .map(|cursor| cursor.row);
            let rows: Vec<u16> = if full {
                full_passes += 1;
                self.reset(builder.settings());
                (0..self.rows).collect()
            } else {
                let mut rows: Vec<u16> = damaged_rows.take().into_iter().flatten().collect();
                // The composition's rows redraw with or without damage: it may have moved.
                rows.extend(preedit_row.into_iter().chain(self.preedit_row));
                rows.sort_unstable();
                rows.dedup();
                replaced.capture(self, &rows);
                rows
            };
            let row_count = self.rows;
            for &y in rows.iter().filter(|y| **y < row_count) {
                self.rebuild_row(builder, grid, screen, y, &mut fill_row);
                rows_rebuilt += 1;
            }
            self.preedit_row = self.draw_preedit(grid, screen);
            self.rebuild_cursor(builder.settings(), grid, screen);
            if BuildInputs::new(grid, builder) == inputs {
                break;
            }
            full = true;
        }
        self.background = row::with_alpha(
            screen.colors.background,
            builder.settings().background_alpha(),
        );
        self.built_with = Some(BuildInputs::new(grid, builder));
        self.preedit_changed = false;
        if full_passes > 0 || !replaced.matches(self) {
            self.revision += 1;
        }
        builder.replaced = replaced;
        let shader_screen = ShaderScreen::from_screen(screen);
        if rows_rebuilt > 0 || self.shader_screen.as_ref() != Some(&shader_screen) {
            self.shader_screen = Some(shader_screen);
            self.shader_screen_revision += 1;
        }
        self.focused = screen.focused;
        RebuildSummary {
            rows_rebuilt,
            full: full_passes > 0,
        }
    }

    pub(crate) fn images(&self) -> &TerminalImages {
        &self.images
    }

    /// Unique to these cells, so the renderer can keep each terminal's uploaded images apart.
    #[must_use]
    pub fn identity(&self) -> u64 {
        self.identity
    }

    /// Changes whenever the backgrounds, foreground lists, or images changed, so an uploaded copy
    /// can tell it is current.
    pub(crate) fn upload_key(&self) -> (u64, u64) {
        (self.identity, self.revision)
    }

    pub(crate) fn grid_size(&self) -> [u16; 2] {
        [self.columns, self.rows]
    }

    pub(crate) fn backgrounds(&self) -> &[CellBackground] {
        &self.backgrounds
    }

    pub(crate) fn foreground_lists(&self) -> &[Vec<CellText>] {
        &self.foregrounds
    }

    pub(crate) fn cursor(&self) -> CursorUniforms {
        self.cursor
    }

    /// The surface color: the default background with the configured opacity.
    pub(crate) fn background(&self) -> [u8; 4] {
        self.background
    }

    pub(crate) fn padding_extend(&self) -> PaddingExtend {
        self.padding_extend
    }

    /// The screen custom shaders read and a key that changes whenever it changed, also across
    /// tabs.
    pub(crate) fn shader_screen(&self) -> Option<(&ShaderScreen, (u64, u64))> {
        let screen = self.shader_screen.as_ref()?;
        Some((screen, (self.identity, self.shader_screen_revision)))
    }

    /// Whether the cells were last built for a focused surface.
    pub(crate) fn focused(&self) -> bool {
        self.focused
    }

    /// The drawn cursor, block or not, as Ghostty's `getCursorGlyph` finds it.
    pub(crate) fn cursor_glyph(&self) -> Option<CursorGlyph> {
        if self.rows == 0 {
            return None;
        }
        let rows = usize::from(self.rows);
        let glyph = self.foregrounds.first()?.first().or_else(|| {
            self.foregrounds
                .get(rows + 1)
                .and_then(|cursors| cursors.first())
        })?;
        Some(CursorGlyph {
            grid_position: glyph.grid_position,
            glyph_size: glyph.glyph_size,
            bearings: glyph.bearings,
            color: glyph.color,
        })
    }

    fn row_backgrounds(&self, y: u16) -> &[CellBackground] {
        let columns = usize::from(self.columns);
        let start = usize::from(y) * columns;
        &self.backgrounds[start..start + columns]
    }

    fn resize(&mut self, columns: u16, rows: u16) {
        self.columns = columns;
        self.rows = rows;
        self.backgrounds = vec![[0; 4]; usize::from(columns) * usize::from(rows)];
        self.foregrounds
            .resize_with(usize::from(rows) + 2, Vec::new);
        self.built_with = None;
    }

    fn reset(&mut self, settings: &CellSettings) {
        self.backgrounds.fill([0; 4]);
        for list in &mut self.foregrounds {
            list.clear();
        }
        self.padding_extend = match settings.padding_color {
            PaddingColor::Background => PaddingExtend::empty(),
            PaddingColor::Extend | PaddingColor::ExtendAlways => PaddingExtend::all(),
        };
    }

    fn rebuild_row(
        &mut self,
        builder: &mut CellBuilder,
        grid: &mut FontGrid,
        screen: &ScreenState<'_>,
        y: u16,
        fill_row: &mut impl FnMut(u16, &mut RowInput),
    ) {
        builder.row.clear();
        fill_row(y, &mut builder.row);
        let columns = usize::from(self.columns);
        let start = usize::from(y) * columns;
        let backgrounds = &mut self.backgrounds[start..start + columns];
        backgrounds.fill([0; 4]);
        let foregrounds = &mut self.foregrounds[usize::from(y) + 1];
        foregrounds.clear();
        if builder.settings.padding_color == PaddingColor::Extend {
            let extend = !row::never_extends_background(&builder.row, screen.colors);
            if y == 0 {
                self.padding_extend.set(PaddingExtend::UP, extend);
            } else if y + 1 == self.rows {
                self.padding_extend.set(PaddingExtend::DOWN, extend);
            }
        }
        let cursor_column = screen
            .cursor
            .position
            .filter(|position| position.row == y)
            .map(|position| position.column);
        row::build_row(
            &mut row::RowContext {
                grid,
                shaper: &mut builder.shaper,
                settings: &builder.settings,
                colors: screen.colors,
                glyphs: &mut builder.glyphs,
            },
            &builder.row,
            &mut row::RowTarget {
                y,
                cursor_column,
                backgrounds,
                foregrounds,
            },
        );
    }

    /// Draws the preedit over the cursor's row, just rebuilt, and returns that row; the cursor
    /// scrolled out of view shows no preedit.
    fn draw_preedit(&mut self, grid: &mut FontGrid, screen: &ScreenState<'_>) -> Option<u16> {
        let preedit = self.preedit.as_ref()?;
        let cursor = screen
            .cursor
            .position
            .filter(|cursor| cursor.row < self.rows && cursor.column < self.columns)?;
        let range = preedit.range(cursor.column, self.columns.saturating_sub(1));
        let columns = usize::from(self.columns);
        let start = usize::from(cursor.row) * columns;
        preedit::draw(
            grid,
            preedit,
            range,
            screen.colors.foreground,
            &mut preedit::PreeditRow {
                y: cursor.row,
                backgrounds: &mut self.backgrounds[start..start + columns],
                foregrounds: &mut self.foregrounds[usize::from(cursor.row) + 1],
            },
        );
        Some(cursor.row)
    }

    fn rebuild_cursor(
        &mut self,
        settings: &CellSettings,
        grid: &mut FontGrid,
        screen: &ScreenState<'_>,
    ) {
        let rows = usize::from(self.rows);
        self.foregrounds[0].clear();
        self.foregrounds[rows + 1].clear();
        self.cursor = CursorUniforms::HIDDEN;
        // Ghostty draws no cursor while an input method composes.
        if self.preedit.is_some() {
            return;
        }
        let Some(cursor) = row::build_cursor(settings, grid, screen) else {
            return;
        };
        if let Some(uniforms) = cursor.uniforms {
            self.cursor = uniforms;
            self.foregrounds[0].push(cursor.instance);
        } else {
            self.foregrounds[rows + 1].push(cursor.instance);
        }
    }
}
