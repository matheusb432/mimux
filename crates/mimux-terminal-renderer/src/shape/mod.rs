//! Text runs and shaping for one terminal row.

mod feature;
#[cfg(target_os = "linux")]
mod shaper;

pub use feature::FontFeature;
#[cfg(target_os = "linux")]
pub use shaper::{RowRuns, ShapeError, ShapedGlyph, ShapedRun, Shaper};

use crate::font::FontStyle;

/// How much of the grid a cell occupies.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CellWidth {
    /// One column.
    #[default]
    Narrow,
    /// The first of two columns.
    Wide,
    /// The second column of a wide character.
    SpacerTail,
    /// The last column of a row whose wide character wrapped to the next row.
    SpacerHead,
}

/// Style attributes that decide run boundaries and font selection.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CellStyle {
    /// Bold and italic selection.
    pub font: FontStyle,
    /// Hidden text (SGR 8).
    pub invisible: bool,
    /// Equal for cells whose remaining attributes, except background, are equal;
    /// cells with different keys never share a run.
    pub appearance_key: u64,
}

/// One cell of a terminal row as the shaper sees it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RowCell<'a> {
    /// The cell's first codepoint, or `None` for an empty cell.
    pub base: Option<char>,
    /// Further codepoints of the cell's grapheme cluster, including selectors and joiners.
    pub extra: &'a [char],
    /// Grid width.
    pub width: CellWidth,
    /// Style.
    pub style: CellStyle,
}

/// Where runs must break besides font and style changes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RunBreaks {
    /// The cursor column, so ligatures never span it.
    pub cursor_column: Option<usize>,
    /// Inclusive first and last selected columns.
    pub selection: Option<(usize, usize)>,
}
