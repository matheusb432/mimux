//! Codepoint classes that decide how a cell's glyph is constrained.
//!
//! Ported from Ghostty 1.4.0's `src/renderer/cell.zig` and its `is_symbol` Unicode
//! property (see `LICENSE-GHOSTTY`).

use super::{
    constraint::{CellSpan, GlyphConstraint},
    nerd_font::nerd_font_constraint,
};

/// Private use characters and the arrow, dingbat, emoticon, enclosed alphanumeric,
/// miscellaneous symbol, pictograph, and transport blocks.
#[must_use]
pub fn is_symbol(codepoint: u32) -> bool {
    matches!(
        codepoint,
        0xE000..=0xF8FF
            | 0xF_0000..=0xF_FFFD
            | 0x10_0000..=0x10_FFFD
            | 0x2190..=0x21FF
            | 0x2460..=0x24FF
            | 0x2600..=0x26FF
            | 0x2700..=0x27BF
            | 0x1_F100..=0x1_F1FF
            | 0x1_F300..=0x1_F5FF
            | 0x1_F600..=0x1_F64F
            | 0x1_F680..=0x1_F6FF
    )
}

/// Box drawing, block elements, legacy computing symbols, and Powerline glyphs.
#[must_use]
pub fn is_graphics_element(codepoint: u32) -> bool {
    matches!(
        codepoint,
        0x2500..=0x259F | 0x1_FB00..=0x1_FBFF | 0x1_CC00..=0x1_CEBF | 0xE0B0..=0xE0D7
    )
}

const SPACE: u32 = 0x20;
const EN_SPACE: u32 = 0x2002;

/// The constraint Ghostty applies to a text glyph for `codepoint`: the Nerd Font
/// rule when one exists, otherwise fit for symbols and none for everything else.
#[must_use]
pub fn constraint_for_codepoint(codepoint: u32) -> GlyphConstraint {
    in_nerd_font_blocks(codepoint)
        .then(|| nerd_font_constraint(codepoint))
        .flatten()
        .unwrap_or(if is_symbol(codepoint) {
            GlyphConstraint::FIT
        } else {
            GlyphConstraint::NONE
        })
}

/// The blocks holding every codepoint [`nerd_font_constraint`] constrains, so most text skips
/// its table.
fn in_nerd_font_blocks(codepoint: u32) -> bool {
    matches!(codepoint, 0x2300..=0x2BFF | 0xE000..=0xF8FF | 0xF_0000..=0xF_FFFD)
}

/// A neighbor of the cell whose glyph is being constrained.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NeighborCell {
    /// The cell is at the row edge.
    Edge,
    /// The neighbor holds no character.
    Empty,
    /// The neighbor's first codepoint.
    Codepoint(u32),
}

/// How many cells a glyph may cover: wide cells always get two; a narrow symbol may
/// spill into a following blank cell unless the previous cell is also a text symbol.
#[must_use]
pub fn constraint_span(
    codepoint: u32,
    is_wide: bool,
    previous: NeighborCell,
    next: NeighborCell,
) -> CellSpan {
    if is_wide {
        return CellSpan::Two;
    }
    if !is_symbol(codepoint) {
        return CellSpan::One;
    }
    if let NeighborCell::Codepoint(previous) = previous
        && is_symbol(previous)
        && !is_graphics_element(previous)
    {
        return CellSpan::One;
    }
    match next {
        NeighborCell::Empty | NeighborCell::Codepoint(SPACE | EN_SPACE) => CellSpan::Two,
        NeighborCell::Edge | NeighborCell::Codepoint(_) => CellSpan::One,
    }
}

#[cfg(test)]
mod tests {
    use super::{NeighborCell, constraint_span, in_nerd_font_blocks};
    use crate::glyph::{constraint::CellSpan, nerd_font::nerd_font_constraint};

    const ICON: u32 = 0xF015;

    #[test]
    fn the_nerd_font_blocks_hold_every_constrained_codepoint() {
        let outside: Vec<u32> = (0..=u32::from(char::MAX))
            .filter(|codepoint| {
                !in_nerd_font_blocks(*codepoint) && nerd_font_constraint(*codepoint).is_some()
            })
            .collect();
        assert_eq!(outside, Vec::<u32>::new());
    }

    #[test]
    fn symbols_spill_into_a_following_blank_cell() {
        assert_eq!(
            constraint_span(
                ICON,
                false,
                NeighborCell::Edge,
                NeighborCell::Codepoint(u32::from(' '))
            ),
            CellSpan::Two
        );
        assert_eq!(
            constraint_span(ICON, false, NeighborCell::Empty, NeighborCell::Empty),
            CellSpan::Two
        );
        assert_eq!(
            constraint_span(
                ICON,
                false,
                NeighborCell::Empty,
                NeighborCell::Codepoint(u32::from('a'))
            ),
            CellSpan::One
        );
        assert_eq!(
            constraint_span(ICON, false, NeighborCell::Empty, NeighborCell::Edge),
            CellSpan::One
        );
    }

    #[test]
    fn adjacent_icons_stay_in_one_cell_but_powerline_neighbors_do_not_count() {
        assert_eq!(
            constraint_span(
                ICON,
                false,
                NeighborCell::Codepoint(ICON),
                NeighborCell::Empty
            ),
            CellSpan::One
        );
        assert_eq!(
            constraint_span(
                ICON,
                false,
                NeighborCell::Codepoint(0xE0B0),
                NeighborCell::Empty
            ),
            CellSpan::Two
        );
    }

    #[test]
    fn text_stays_in_its_grid_width() {
        assert_eq!(
            constraint_span(
                u32::from('a'),
                false,
                NeighborCell::Empty,
                NeighborCell::Empty
            ),
            CellSpan::One
        );
        assert_eq!(
            constraint_span(0x6C34, true, NeighborCell::Empty, NeighborCell::Edge),
            CellSpan::Two
        );
    }
}
