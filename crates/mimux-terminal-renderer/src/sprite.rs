//! Glyphs drawn from the cell metrics instead of a font: text decorations, cursors, and the
//! box-drawing, block, braille, Powerline, branch, and legacy computing characters.
//!
//! Ported from Ghostty 1.4.0's `src/font/sprite` (see `LICENSE-GHOSTTY`). Pixels and
//! rectangles are written to the coverage canvas directly, as Ghostty writes them, so sprites
//! made only of them match Ghostty's pixel for pixel. Ghostty anti-aliases curves and diagonals
//! with z2d; `tiny-skia` rasterizes those paths here, so their edges may differ slightly.

mod block_elements;
mod box_drawing;
mod braille;
mod branch;
mod canvas;
mod decoration;
mod geometric_shapes;
mod geometry;
mod inset;
mod legacy_computing;
mod legacy_computing_supplement;
mod powerline;
#[cfg(test)]
mod tests;

use std::ops::RangeInclusive;

use canvas::Canvas;

use crate::{
    atlas::{AtlasFormat, Bitmap},
    glyph::constraint::CellSpan,
    metrics::CellMetrics,
};

/// A glyph the renderer draws itself.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Sprite {
    /// Single underline.
    Underline,
    /// Two underlines around the single underline's position.
    UnderlineDouble,
    /// Underline dots.
    UnderlineDotted,
    /// Underline dashes.
    UnderlineDashed,
    /// Wavy underline.
    UnderlineCurly,
    /// Strikethrough line.
    Strikethrough,
    /// Overline.
    Overline,
    /// Filled block cursor.
    CursorRect,
    /// Outlined block cursor.
    CursorHollowRect,
    /// Vertical bar cursor at the cell's left edge.
    CursorBar,
    /// Underline cursor.
    CursorUnderline,
    /// A character drawn in place of any font's glyph.
    Codepoint(SpriteCodepoint),
}

/// Where cache ids for sprites other than characters start: just past Unicode, as Ghostty
/// numbers them.
const DECORATION_CACHE_ID_START: u32 = 0x20_0000;

impl Sprite {
    /// Distinguishes sprites in the font grid's glyph cache: a character's codepoint, or a value
    /// past Unicode for the others.
    pub(crate) const fn cache_id(self) -> u32 {
        let decoration = match self {
            Self::Codepoint(codepoint) => return codepoint.0,
            Self::Underline => 0,
            Self::UnderlineDouble => 1,
            Self::UnderlineDotted => 2,
            Self::UnderlineDashed => 3,
            Self::UnderlineCurly => 4,
            Self::Strikethrough => 5,
            Self::Overline => 6,
            Self::CursorRect => 7,
            Self::CursorHollowRect => 8,
            Self::CursorBar => 9,
            Self::CursorUnderline => 10,
        };
        DECORATION_CACHE_ID_START + decoration
    }
}

/// A codepoint Ghostty 1.4.0 draws itself rather than taking from a font.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SpriteCodepoint(u32);

impl SpriteCodepoint {
    /// The sprite for `codepoint`, or `None` when fonts draw it.
    #[must_use]
    pub fn new(codepoint: u32) -> Option<Self> {
        draw_function(codepoint).map(|_| Self(codepoint))
    }

    /// The codepoint.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

type DrawFunction = fn(u32, &mut Canvas, &CellMetrics);

/// The codepoints each Unicode block's drawing covers, as Ghostty 1.4.0 lists them.
const CODEPOINT_RANGES: [(RangeInclusive<u32>, DrawFunction); 25] = [
    (0x2500..=0x257F, box_drawing::draw),
    (0x2580..=0x259F, block_elements::draw),
    (0x25E2..=0x25E5, geometric_shapes::draw),
    (0x25F8..=0x25FA, geometric_shapes::draw),
    (0x25FF..=0x25FF, geometric_shapes::draw),
    (0x2800..=0x28FF, braille::draw),
    (0xE0B0..=0xE0BF, powerline::draw),
    (0xE0D2..=0xE0D2, powerline::draw),
    (0xE0D4..=0xE0D4, powerline::draw),
    (0xF5D0..=0xF60D, branch::draw),
    (0x1CC1B..=0x1CC1E, legacy_computing_supplement::draw),
    (0x1CC21..=0x1CC2F, legacy_computing_supplement::draw),
    (0x1CC30..=0x1CC3F, legacy_computing_supplement::draw),
    (0x1CD00..=0x1CDE5, legacy_computing_supplement::draw),
    (0x1CE00..=0x1CE01, legacy_computing_supplement::draw),
    (0x1CE0B..=0x1CE0C, legacy_computing_supplement::draw),
    (0x1CE16..=0x1CE19, legacy_computing_supplement::draw),
    (0x1CE51..=0x1CE8F, legacy_computing_supplement::draw),
    (0x1CE90..=0x1CEAF, legacy_computing_supplement::draw),
    (0x1FB00..=0x1FB9F, legacy_computing::draw),
    (0x1FBA0..=0x1FBAF, legacy_computing::draw),
    (0x1FBBD..=0x1FBBF, legacy_computing::draw),
    (0x1FBCE..=0x1FBCF, legacy_computing::draw),
    (0x1FBD0..=0x1FBDF, legacy_computing::draw),
    (0x1FBE0..=0x1FBEF, legacy_computing::draw),
];

fn draw_function(codepoint: u32) -> Option<DrawFunction> {
    CODEPOINT_RANGES
        .iter()
        .find(|(range, _)| range.contains(&codepoint))
        .map(|(_, draw)| *draw)
}

/// A drawn sprite, trimmed to its visible pixels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RasterizedSprite {
    /// Coverage bitmap; empty when the sprite draws nothing.
    pub bitmap: Bitmap,
    /// Distance from the cell's left edge to the bitmap's left edge.
    pub offset_x: i32,
    /// Distance from the cell's bottom edge up to the bitmap's top edge.
    pub offset_y: i32,
}

/// Draws `sprite` over `span` cells. The block, hollow block, and bar cursors take the cursor
/// height, centered in the cell, as Ghostty 1.4.0's `adjust-cursor-height` asks.
#[must_use]
pub fn rasterize_sprite(sprite: Sprite, metrics: &CellMetrics, span: CellSpan) -> RasterizedSprite {
    let width = match span {
        CellSpan::One => metrics.cell_width,
        CellSpan::Two => metrics.cell_width.saturating_mul(2),
    };
    let height = match sprite {
        Sprite::CursorRect | Sprite::CursorHollowRect | Sprite::CursorBar => metrics.cursor_height,
        _ => metrics.cell_height,
    };
    let Some(mut canvas) = Canvas::new(width, height) else {
        return RasterizedSprite {
            bitmap: Bitmap::empty(AtlasFormat::Grayscale),
            offset_x: 0,
            offset_y: 0,
        };
    };
    match sprite {
        Sprite::Underline => decoration::underline(&mut canvas, metrics),
        Sprite::UnderlineDouble => decoration::underline_double(&mut canvas, metrics),
        Sprite::UnderlineDotted => decoration::underline_dotted(&mut canvas, metrics),
        Sprite::UnderlineDashed => decoration::underline_dashed(&mut canvas, metrics),
        Sprite::UnderlineCurly => decoration::underline_curly(&mut canvas, metrics),
        Sprite::Strikethrough => decoration::strikethrough(&mut canvas, metrics),
        Sprite::Overline => decoration::overline(&mut canvas, metrics),
        Sprite::CursorRect => decoration::cursor_rect(&mut canvas),
        Sprite::CursorHollowRect => decoration::cursor_hollow_rect(&mut canvas, metrics),
        Sprite::CursorBar => decoration::cursor_bar(&mut canvas, metrics),
        Sprite::CursorUnderline => decoration::cursor_underline(&mut canvas, metrics),
        Sprite::Codepoint(codepoint) => {
            if let Some(draw) = draw_function(codepoint.0) {
                draw(codepoint.0, &mut canvas, metrics);
            }
        }
    }
    let mut rasterized = canvas.into_sprite();
    let centering = (i64::from(metrics.cell_height) - i64::from(height)) / 2;
    rasterized.offset_y = rasterized
        .offset_y
        .saturating_add(i32::try_from(centering).unwrap_or(i32::MAX));
    rasterized
}
