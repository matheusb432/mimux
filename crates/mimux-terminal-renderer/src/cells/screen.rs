//! The terminal screen as the cell builder reads it.

use std::ops::{Range, RangeInclusive};

use bitflags::bitflags;
use mimux_models::rgb_color::RgbColor;

use crate::shape::CellWidth;

/// A color as the program chose it; [`ScreenColors`] resolves defaults and palette entries.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CellColor {
    /// The screen's default foreground or background.
    #[default]
    Default,
    /// An entry of the screen's 256-color palette.
    Palette(u8),
    /// A direct color.
    Rgb(RgbColor),
}

/// How a cell is underlined.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum UnderlineStyle {
    /// No underline.
    #[default]
    None,
    /// One straight line.
    Single,
    /// Two straight lines.
    Double,
    /// A wave.
    Curly,
    /// Dots.
    Dotted,
    /// Dashes.
    Dashed,
}

bitflags! {
    /// SGR attributes the renderer draws.
    #[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
    pub struct SgrAttributes: u8 {
        /// Selects a bold face.
        const BOLD = 1;
        /// Selects an italic face.
        const ITALIC = 1 << 1;
        /// Draws text and decorations translucent.
        const FAINT = 1 << 2;
        /// Swaps the foreground and background.
        const INVERSE = 1 << 3;
        /// Draws the background only.
        const INVISIBLE = 1 << 4;
        /// Strikes text through.
        const STRIKETHROUGH = 1 << 5;
        /// Draws a line above text.
        const OVERLINE = 1 << 6;
    }
}

/// The SGR state a program set on a cell.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct SgrStyle {
    /// Text color.
    pub foreground: CellColor,
    /// Cell color.
    pub background: CellColor,
    /// Underline color; the text color when default.
    pub underline_color: CellColor,
    /// Underline shape.
    pub underline: UnderlineStyle,
    /// Attribute flags.
    pub attributes: SgrAttributes,
}

impl SgrStyle {
    pub(super) fn has(&self, attribute: SgrAttributes) -> bool {
        self.attributes.contains(attribute)
    }

    pub(super) fn foreground_rgb(&self, colors: &ScreenColors) -> RgbColor {
        match self.foreground {
            CellColor::Default => colors.foreground,
            CellColor::Palette(index) => colors.palette[usize::from(index)],
            CellColor::Rgb(color) => color,
        }
    }

    /// The explicit cell color, or `None` for the default background.
    pub(super) fn background_rgb(&self, colors: &ScreenColors) -> Option<RgbColor> {
        explicit_rgb(self.background, colors)
    }

    pub(super) fn underline_rgb(&self, colors: &ScreenColors) -> Option<RgbColor> {
        explicit_rgb(self.underline_color, colors)
    }
}

fn explicit_rgb(color: CellColor, colors: &ScreenColors) -> Option<RgbColor> {
    match color {
        CellColor::Default => None,
        CellColor::Palette(index) => Some(colors.palette[usize::from(index)]),
        CellColor::Rgb(color) => Some(color),
    }
}

/// The colors cells resolve against, including program overrides such as OSC 4, 10, and 11.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScreenColors {
    /// Default text color.
    pub foreground: RgbColor,
    /// Default cell color, which also fills the surface.
    pub background: RgbColor,
    /// The 256-color palette.
    pub palette: [RgbColor; 256],
}

/// A cell in the visible grid, counted from the top-left cell.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CellPosition {
    /// Column from the left.
    pub column: u16,
    /// Row from the top.
    pub row: u16,
}

/// The cursor shape a program or the configuration requests.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CursorShape {
    /// Filled block.
    #[default]
    Block,
    /// Outlined block.
    BlockHollow,
    /// Vertical bar at the cell's left edge.
    Bar,
    /// Line under the cell.
    Underline,
}

/// The terminal cursor and the cell it covers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScreenCursor {
    /// `None` while the cursor is scrolled out of the visible grid.
    pub position: Option<CellPosition>,
    /// Whether the program shows the cursor.
    pub visible: bool,
    /// Whether the cursor blinks.
    pub blinking: bool,
    /// Requested shape.
    pub shape: CursorShape,
    /// The program's or the configuration's cursor color; `None` lets the renderer choose.
    pub color: Option<RgbColor>,
    /// Style of the cell under the cursor, for colors that follow the cell.
    pub cell_style: SgrStyle,
    /// Width of the cell under the cursor; a cursor on a wide character covers both columns.
    pub cell_width: CellWidth,
}

/// What one rebuild reads besides the rows themselves.
#[derive(Clone, Copy, Debug)]
pub struct ScreenState<'a> {
    /// Grid width in cells.
    pub columns: u16,
    /// Grid height in cells.
    pub rows: u16,
    /// Defaults and palette.
    pub colors: &'a ScreenColors,
    /// Cursor.
    pub cursor: ScreenCursor,
    /// Every row changed, such as after a resize or a palette change.
    pub fully_damaged: bool,
    /// Whether the surface has keyboard focus; an unfocused cursor draws hollow.
    pub focused: bool,
    /// The blink phase: `false` hides a blinking cursor. The caller owns the blink timer.
    pub cursor_blink_visible: bool,
}

/// One row of cells, refilled for every row the builder rebuilds.
#[derive(Debug, Default)]
pub struct RowInput {
    pub(super) cells: Vec<InputCell>,
    pub(super) codepoints: Vec<char>,
    pub(super) selection: Option<(u16, u16)>,
}

#[derive(Clone, Debug)]
pub(super) struct InputCell {
    pub(super) base: Option<char>,
    pub(super) extra: Range<usize>,
    pub(super) width: CellWidth,
    pub(super) style: SgrStyle,
}

impl RowInput {
    /// Appends the next cell: its grapheme cluster, empty for blank cells and spacers.
    pub fn push_cell(&mut self, text: &str, width: CellWidth, style: SgrStyle) {
        let mut characters = text.chars();
        let base = characters.next();
        let start = self.codepoints.len();
        self.codepoints.extend(characters);
        self.cells.push(InputCell {
            base,
            extra: start..self.codepoints.len(),
            width,
            style,
        });
    }

    /// Marks the selected columns of the row.
    pub fn select_columns(&mut self, columns: Option<RangeInclusive<u16>>) {
        self.selection = columns.map(|columns| (*columns.start(), *columns.end()));
    }

    pub(super) fn clear(&mut self) {
        self.cells.clear();
        self.codepoints.clear();
        self.selection = None;
    }

    pub(super) fn extra(&self, cell: &InputCell) -> &[char] {
        self.codepoints.get(cell.extra.clone()).unwrap_or_default()
    }

    pub(super) fn is_selected(&self, column: usize) -> bool {
        self.selection
            .is_some_and(|(first, last)| (usize::from(first)..=usize::from(last)).contains(&column))
    }
}
