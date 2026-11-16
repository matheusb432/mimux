//! Text an input method is composing, drawn at the cursor as Ghostty 1.4.0 draws it: the
//! `Preedit.range` of `src/renderer/State.zig` places it, `rebuildRow` in
//! `src/renderer/generic.zig` leaves the covered cells empty, and `addPreeditCell` draws each
//! character unshaped in the default foreground over a single underline. The cursor is hidden
//! meanwhile.

use mimux_models::rgb_color::RgbColor;

use super::{CellBackground, CellText, row};
use crate::{
    font::{FontGrid, FontStyle, GlyphRenderOptions, Presentation},
    glyph::constraint::{CellSpan, GlyphConstraint},
    sprite::Sprite,
};

/// One character of composing text and whether it takes two cells.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PreeditCell {
    pub character: char,
    pub wide: bool,
}

/// Composing text; never empty.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Preedit(Vec<PreeditCell>);

impl Preedit {
    /// `None` for no cells, which shows no composition.
    #[must_use]
    pub fn new(cells: Vec<PreeditCell>) -> Option<Self> {
        (!cells.is_empty()).then_some(Self(cells))
    }

    #[must_use]
    pub fn cells(&self) -> &[PreeditCell] {
        &self.0
    }

    /// Where the text goes when the cursor is at `start` and `last` is the last column: it
    /// shifts left to end on the grid, and text wider than the space from `start` to the edge
    /// keeps its last characters up to the first that does not fit, as Ghostty counts them.
    pub(super) fn range(&self, start: u16, last: u16) -> PreeditRange {
        let available = usize::from(last.saturating_sub(start)) + 1;
        let mut width = 0;
        let mut skipped = 0;
        for (index, cell) in self.0.iter().enumerate().rev() {
            width += if cell.wide { 2 } else { 1 };
            if width > available {
                skipped = index;
                break;
            }
        }
        let width = u16::try_from(width).unwrap_or(u16::MAX);
        let end = start.saturating_add(width.saturating_sub(1));
        let shift = end.saturating_sub(last);
        PreeditRange {
            first: start.saturating_sub(shift),
            last: end.saturating_sub(shift),
            skipped,
        }
    }
}

/// The columns a preedit covers, inclusive, and how many leading characters do not fit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PreeditRange {
    pub(super) first: u16,
    pub(super) last: u16,
    pub(super) skipped: usize,
}

/// One row's cells, which the preedit replaces in part.
pub(super) struct PreeditRow<'a> {
    pub(super) y: u16,
    pub(super) backgrounds: &'a mut [CellBackground],
    pub(super) foregrounds: &'a mut Vec<CellText>,
}

/// Empties the covered cells of a built row and draws `preedit` over them in `foreground`.
pub(super) fn draw(
    grid: &mut FontGrid,
    preedit: &Preedit,
    range: PreeditRange,
    foreground: RgbColor,
    row: &mut PreeditRow<'_>,
) {
    let covered = range.first..=range.last;
    for (column, background) in row.backgrounds.iter_mut().enumerate() {
        if u16::try_from(column).is_ok_and(|column| covered.contains(&column)) {
            *background = [0; 4];
        }
    }
    row.foregrounds
        .retain(|instance| !covered.contains(&instance.grid_position[0]));
    let columns = u16::try_from(row.backgrounds.len()).unwrap_or(u16::MAX);
    let [red, green, blue] = foreground.components();
    let color = [red, green, blue, u8::MAX];
    let mut x = range.first;
    for cell in preedit.cells().iter().skip(range.skipped) {
        if x >= columns {
            break;
        }
        push_character(grid, cell.character, [x, row.y], color, row.foregrounds);
        let span = if cell.wide && x + 1 < columns { 2 } else { 1 };
        for column in x..x + span {
            row.foregrounds.extend(row::sprite_instance(
                grid,
                Sprite::Underline,
                CellSpan::One,
                [column, row.y],
                color,
            ));
        }
        x = x.saturating_add(if cell.wide { 2 } else { 1 });
    }
}

fn push_character(
    grid: &mut FontGrid,
    character: char,
    grid_position: [u16; 2],
    color: [u8; 4],
    foregrounds: &mut Vec<CellText>,
) {
    let options = GlyphRenderOptions {
        constraint: GlyphConstraint::NONE,
        constraint_span: CellSpan::One,
    };
    let rendered = match grid.render_codepoint(
        u32::from(character),
        FontStyle::Regular,
        Some(Presentation::Text),
        options,
    ) {
        Ok(Some(rendered)) => rendered,
        Ok(None) => {
            tracing::warn!(?character, "no font draws a preedit character");
            return;
        }
        Err(error) => {
            tracing::warn!(%error, ?character, "rendering a preedit character failed");
            return;
        }
    };
    if rendered.region.width == 0 || rendered.region.height == 0 {
        return;
    }
    foregrounds.push(CellText {
        glyph_position: [rendered.region.x, rendered.region.y],
        glyph_size: [rendered.region.width, rendered.region.height],
        bearings: [
            row::bearing(rendered.offset_x),
            row::bearing(rendered.offset_y),
        ],
        grid_position,
        color,
        atlas: CellText::ATLAS_GRAYSCALE,
        flags: 0,
        padding: [0; 2],
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preedit(text: &str) -> Preedit {
        Preedit::new(
            text.chars()
                .map(|character| PreeditCell {
                    character,
                    wide: !character.is_ascii(),
                })
                .collect(),
        )
        .unwrap()
    }

    fn range(text: &str, start: u16, last: u16) -> (u16, u16, usize) {
        let range = preedit(text).range(start, last);
        (range.first, range.last, range.skipped)
    }

    #[test]
    fn preedits_cover_their_own_cells_from_the_cursor_and_shift_left_to_fit() {
        assert_eq!(Preedit::new(Vec::new()), None);
        assert_eq!(range("a", 2, 9), (2, 2, 0));
        assert_eq!(range("가", 2, 9), (2, 3, 0));
        assert_eq!(range("abc", 2, 9), (2, 4, 0));
        // Ending past the last column shifts the text left just enough to end on it.
        assert_eq!(range("가", 9, 9), (8, 9, 0));
        assert_eq!(range("abc", 8, 9), (7, 9, 0));
        assert_eq!(range("日本", 7, 9), (6, 9, 0));
    }

    #[test]
    fn a_preedit_replaces_the_cells_at_the_cursor_and_hides_the_cursor() {
        use crate::{
            cells::{
                CellBuilder, CellPosition, CellSettings, CursorShape, ScreenColors, ScreenCursor,
                ScreenState, SgrStyle, TerminalCells,
            },
            font::{FontGridConfig, FontSize},
            shape::{CellWidth, Shaper},
        };

        let size = FontSize::new(12.0, 96, 96).unwrap();
        let mut grid = match FontGrid::new(&FontGridConfig::new(size)) {
            Ok(grid) => grid,
            Err(error) => {
                eprintln!("skipping: no font for the preedit cells: {error}");
                return;
            }
        };
        let foreground = RgbColor::from_rgb(0xd0, 0xd4, 0xd8);
        let colors = ScreenColors {
            foreground,
            background: RgbColor::from_rgb(0x10, 0x14, 0x18),
            palette: [RgbColor::from_rgb(0x80, 0x80, 0x80); 256],
        };
        let screen = ScreenState {
            columns: 12,
            rows: 1,
            colors: &colors,
            cursor: ScreenCursor {
                position: Some(CellPosition { column: 6, row: 0 }),
                visible: true,
                shape: CursorShape::Block,
                ..ScreenCursor::default()
            },
            fully_damaged: false,
            focused: true,
            cursor_blink_visible: true,
        };
        let red = SgrStyle {
            background: crate::cells::CellColor::Rgb(RgbColor::from_rgb(0xcc, 0x33, 0x22)),
            ..SgrStyle::default()
        };
        let mut builder = CellBuilder::new(CellSettings::default(), Shaper::new(&[]));
        let mut cells = TerminalCells::new();
        let fill = |_, input: &mut crate::cells::RowInput| {
            for character in "hello world!".chars() {
                input.push_cell(&character.to_string(), CellWidth::Narrow, red);
            }
        };
        let mut rebuild = |cells: &mut TerminalCells, grid: &mut FontGrid| {
            cells.rebuild(&mut builder, grid, &screen, [0], fill);
        };
        let instances_at = |cells: &TerminalCells, column: u16| {
            cells.foreground_lists()[1]
                .iter()
                .filter(|instance| instance.grid_position == [column, 0])
                .count()
        };
        rebuild(&mut cells, &mut grid);
        assert_eq!(cells.cursor().position, [6, 0]);

        cells.set_preedit(Some(&preedit("日本")));
        rebuild(&mut cells, &mut grid);
        let [red_r, red_g, red_b] = RgbColor::from_rgb(0xcc, 0x33, 0x22).components();
        let backgrounds = cells.backgrounds();
        assert_eq!(backgrounds[5], [red_r, red_g, red_b, u8::MAX]);
        assert!(
            backgrounds[6..=9]
                .iter()
                .all(|background| *background == [0; 4])
        );
        // The cell after the text keeps its background and character.
        assert_eq!(backgrounds[10], [red_r, red_g, red_b, u8::MAX]);
        // Each character draws its glyph and an underline per covered cell.
        assert_eq!(instances_at(&cells, 6), 2);
        assert_eq!(instances_at(&cells, 7), 1);
        assert_eq!(instances_at(&cells, 8), 2);
        assert_eq!(instances_at(&cells, 10), 1);
        let [red, green, blue] = foreground.components();
        assert!(
            cells.foreground_lists()[1]
                .iter()
                .filter(|instance| (6..=9).contains(&instance.grid_position[0]))
                .all(|instance| instance.color == [red, green, blue, u8::MAX])
        );
        assert_eq!(cells.cursor().position, [u16::MAX, u16::MAX]);
        assert_eq!(cells.foreground_lists()[0], []);

        cells.set_preedit(None);
        rebuild(&mut cells, &mut grid);
        assert_eq!(cells.cursor().position, [6, 0]);
        assert_eq!(cells.backgrounds()[7], [red_r, red_g, red_b, u8::MAX]);
    }

    #[test]
    fn preedits_wider_than_the_space_drop_their_first_characters() {
        // Five cells from column 5: six of seven characters remain, shifted left.
        assert_eq!(range("abcdefg", 5, 9), (4, 9, 1));
        assert_eq!(range("日本語", 6, 9), (4, 9, 0));
    }
}
