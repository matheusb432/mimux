use std::ops::RangeInclusive;

use bitflags::bitflags;

use crate::{geometry::ViewportPosition, image::FrameImages};

/// An owned copy of the viewport for a renderer, refreshed in place by
/// [`TerminalEngine::update_frame`](crate::TerminalEngine::update_frame).
///
/// The frame accumulates which rows changed until the renderer calls [`RenderFrame::clear_damage`],
/// so a renderer that skips updates still sees every changed row.
#[derive(Clone, Debug)]
pub struct RenderFrame {
    columns: u16,
    rows: Vec<FrameRow>,
    row_damage: Vec<bool>,
    full_damage: bool,
    pub(crate) cursor: FrameCursor,
    pub(crate) foreground: Rgb,
    pub(crate) background: Rgb,
    pub(crate) palette: Box<[Rgb; 256]>,
    pub(crate) images: FrameImages,
}

impl Default for RenderFrame {
    fn default() -> Self {
        Self {
            columns: 0,
            rows: Vec::new(),
            row_damage: Vec::new(),
            full_damage: true,
            cursor: FrameCursor::default(),
            foreground: Rgb::default(),
            background: Rgb::default(),
            palette: Box::new([Rgb::default(); 256]),
            images: FrameImages::default(),
        }
    }
}

impl RenderFrame {
    #[must_use]
    pub fn columns(&self) -> u16 {
        self.columns
    }

    /// Viewport rows from top to bottom.
    #[must_use]
    pub fn rows(&self) -> &[FrameRow] {
        &self.rows
    }

    #[must_use]
    pub fn cursor(&self) -> FrameCursor {
        self.cursor
    }

    /// Foreground for cells whose color is [`CellColor::Default`].
    #[must_use]
    pub fn foreground(&self) -> Rgb {
        self.foreground
    }

    /// Background for cells whose color is [`CellColor::Default`].
    #[must_use]
    pub fn background(&self) -> Rgb {
        self.background
    }

    /// The 256-color palette that [`CellColor::Palette`] indexes, including program overrides.
    #[must_use]
    pub fn palette(&self) -> &[Rgb; 256] {
        &self.palette
    }

    /// The kitty graphics images the viewport shows.
    #[must_use]
    pub fn images(&self) -> &FrameImages {
        &self.images
    }

    /// Whether the whole viewport must be redrawn, such as after a resize or palette change.
    #[must_use]
    pub fn is_fully_damaged(&self) -> bool {
        self.full_damage
    }

    /// Rows changed since the last [`RenderFrame::clear_damage`], from top to bottom.
    pub fn damaged_rows(&self) -> impl Iterator<Item = u16> + '_ {
        (0_u16..)
            .zip(&self.row_damage)
            .filter_map(|(index, damaged)| (self.full_damage || *damaged).then_some(index))
    }

    /// Marks every row as drawn.
    pub fn clear_damage(&mut self) {
        self.full_damage = false;
        self.row_damage.fill(false);
    }

    /// Copies what `source` changed since its damage was last cleared into this frame, which
    /// keeps the copied rows as damage until its own [`RenderFrame::clear_damage`], then clears
    /// `source`'s damage. Rows `source` left undamaged are the ones an earlier copy took, so a
    /// renderer can keep a copy current while holding a shared frame only for the copy.
    pub fn take_changes_from(&mut self, source: &mut Self) {
        let reshaped = self.columns != source.columns || self.rows.len() != source.rows.len();
        if reshaped {
            self.columns = source.columns;
            self.rows.resize_with(source.rows.len(), FrameRow::default);
            self.row_damage.resize(source.rows.len(), false);
        }
        if reshaped || source.full_damage {
            self.full_damage = true;
            for (row, source_row) in self.rows.iter_mut().zip(&source.rows) {
                row.copy_from(source_row);
            }
        } else {
            for ((row, damaged), (source_row, _)) in self
                .rows
                .iter_mut()
                .zip(&mut self.row_damage)
                .zip(source.rows.iter().zip(&source.row_damage))
                .filter(|(_, (_, source_damaged))| **source_damaged)
            {
                row.copy_from(source_row);
                *damaged = true;
            }
        }
        self.cursor = source.cursor;
        self.foreground = source.foreground;
        self.background = source.background;
        *self.palette = *source.palette;
        self.images.clone_from(&source.images);
        source.clear_damage();
    }

    pub(crate) fn reshape(&mut self, columns: u16, rows: u16) {
        self.columns = columns;
        self.rows.resize_with(usize::from(rows), FrameRow::default);
        for row in &mut self.rows {
            row.clear();
            row.cells.reserve_exact(usize::from(columns));
        }
        self.row_damage.resize(usize::from(rows), false);
        self.full_damage = true;
    }

    pub(crate) fn mark_fully_damaged(&mut self) {
        self.full_damage = true;
    }

    pub(crate) fn row_for_update(&mut self, index: usize) -> Option<&mut FrameRow> {
        let row = self.rows.get_mut(index)?;
        if let Some(damaged) = self.row_damage.get_mut(index) {
            *damaged = true;
        }
        Some(row)
    }
}

/// One viewport row: its cells and the text each cell draws.
#[derive(Clone, Debug, Default)]
pub struct FrameRow {
    text: String,
    cells: Vec<CellLocation>,
    styles: Vec<CellStyle>,
    selected_columns: Option<(u16, u16)>,
}

// Rows have at most u16::MAX columns. Neighboring cells with identical styling
// share an entry, including the two columns of a wide character.
#[derive(Clone, Copy, Debug)]
struct CellLocation {
    text_end: u32,
    style_index: u16,
    width: CellWidth,
}

impl FrameRow {
    /// The row's cells in column order, including wide-character spacers.
    pub fn cells(&self) -> impl ExactSizeIterator<Item = FrameCell<'_>> {
        self.cells
            .iter()
            .enumerate()
            .map(|(column, location)| self.read_cell(column, *location))
    }

    #[must_use]
    pub fn cell(&self, column: usize) -> Option<FrameCell<'_>> {
        let location = self.cells.get(column)?;
        Some(self.read_cell(column, *location))
    }

    fn read_cell(&self, column: usize, location: CellLocation) -> FrameCell<'_> {
        let start = if column == 0 {
            0
        } else {
            self.cells[column - 1].text_end
        };
        FrameCell {
            text: self
                .text
                .get(start as usize..location.text_end as usize)
                .unwrap_or_default(),
            width: location.width,
            style: self.styles[usize::from(location.style_index)],
        }
    }

    /// The row's text with one entry per non-spacer cell, blank cells as spaces.
    #[must_use]
    pub fn text(&self) -> String {
        self.cells()
            .filter(|cell| !cell.width.is_spacer())
            .map(|cell| match cell.text() {
                "" => " ",
                text => text,
            })
            .collect()
    }

    /// Columns covered by the selection on this row, inclusive.
    #[must_use]
    pub fn selected_columns(&self) -> Option<RangeInclusive<u16>> {
        self.selected_columns.map(|(start, end)| start..=end)
    }

    pub(crate) fn clear(&mut self) {
        self.text.clear();
        self.cells.clear();
        self.styles.clear();
        self.selected_columns = None;
    }

    /// Becomes a copy of `source`, reusing this row's allocations.
    fn copy_from(&mut self, source: &Self) {
        self.text.clone_from(&source.text);
        self.cells.clone_from(&source.cells);
        self.styles.clone_from(&source.styles);
        self.selected_columns = source.selected_columns;
    }

    pub(crate) fn set_selected_columns(&mut self, columns: Option<(u16, u16)>) {
        self.selected_columns = columns;
    }

    pub(crate) fn push_cell(&mut self, codepoints: &[char], width: CellWidth, style: CellStyle) {
        self.text.extend(codepoints);
        if self.styles.last() != Some(&style) {
            self.styles.push(style);
        }
        self.cells.push(CellLocation {
            text_end: text_offset(&self.text),
            style_index: u16::try_from(self.styles.len() - 1).unwrap_or(u16::MAX),
            width,
        });
    }
}

fn text_offset(text: &str) -> u32 {
    u32::try_from(text.len()).unwrap_or(u32::MAX)
}

/// One grid cell borrowed from its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameCell<'a> {
    text: &'a str,
    width: CellWidth,
    style: CellStyle,
}

impl<'a> FrameCell<'a> {
    /// The grapheme cluster this cell draws; empty for blanks and wide-character spacers.
    #[must_use]
    pub fn text(&self) -> &'a str {
        self.text
    }

    #[must_use]
    pub fn width(&self) -> CellWidth {
        self.width
    }

    #[must_use]
    pub fn style(&self) -> CellStyle {
        self.style
    }
}

/// How many columns a cell's text occupies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CellWidth {
    #[default]
    Narrow,
    /// The first of two columns holding a wide character.
    Wide,
    /// The second column of a wide character; draws nothing.
    SpacerTail,
    /// The last column of a row whose wide character wrapped to the next row; draws nothing.
    SpacerHead,
}

impl CellWidth {
    #[must_use]
    pub fn is_spacer(self) -> bool {
        matches!(self, Self::SpacerTail | Self::SpacerHead)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// A color as the program chose it; resolve palette and default colors through the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CellColor {
    #[default]
    Default,
    Palette(u8),
    Rgb(Rgb),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CellStyle {
    pub foreground: CellColor,
    pub background: CellColor,
    pub underline_color: CellColor,
    pub underline: UnderlineStyle,
    pub flags: StyleFlags,
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct StyleFlags: u8 {
        const BOLD = 1;
        const ITALIC = 1 << 1;
        const FAINT = 1 << 2;
        const BLINK = 1 << 3;
        const INVERSE = 1 << 4;
        const INVISIBLE = 1 << 5;
        const STRIKETHROUGH = 1 << 6;
        const OVERLINE = 1 << 7;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UnderlineStyle {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCursor {
    /// `None` while the cursor is scrolled out of the viewport.
    pub position: Option<ViewportPosition>,
    pub visible: bool,
    pub blinking: bool,
    pub shape: CursorShape,
    /// The program's cursor color override; `None` means the configured cursor color.
    pub color: Option<Rgb>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorShape {
    #[default]
    Block,
    BlockHollow,
    Bar,
    Underline,
}

/// What one [`TerminalEngine::update_frame`](crate::TerminalEngine::update_frame) call changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameDamage {
    Clean,
    Partial,
    Full,
}

// Renderers receive frames from the terminal thread.
const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<RenderFrame>();
};
