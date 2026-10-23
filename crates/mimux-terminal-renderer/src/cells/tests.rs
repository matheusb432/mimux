//! Cell building over the host's default monospace font; each test skips with a message when
//! fontconfig offers no font at all.

use std::cell::RefCell;

use mimux_models::{
    ghostty::config::{BackgroundOpacity, TerminalColor},
    rgb_color::RgbColor,
};

use super::*;
use crate::{
    font::{FontGridConfig, FontSize},
    shape::CellWidth,
};

const FOREGROUND: RgbColor = RgbColor::from_rgb(0xd0, 0xd4, 0xd8);
const BACKGROUND: RgbColor = RgbColor::from_rgb(0x10, 0x14, 0x18);
const RED: RgbColor = RgbColor::from_rgb(0xcc, 0x33, 0x22);
const TRUE_BLUE: RgbColor = RgbColor::from_rgb(0x20, 0x40, 0xa0);
const SELECTION_BACKGROUND: RgbColor = RgbColor::from_rgb(0x3a, 0x5a, 0x8c);
const SELECTION_FOREGROUND: RgbColor = RgbColor::from_rgb(0xf0, 0xf0, 0xf0);
const CURSOR: RgbColor = RgbColor::from_rgb(0xe8, 0xc0, 0x6a);

fn rgba(color: RgbColor, alpha: u8) -> [u8; 4] {
    let [red, green, blue] = color.components();
    [red, green, blue, alpha]
}

fn colors() -> ScreenColors {
    let mut palette = [RgbColor::from_rgb(0x80, 0x80, 0x80); 256];
    palette[1] = RED;
    ScreenColors {
        foreground: FOREGROUND,
        background: BACKGROUND,
        palette,
    }
}

type Row = Vec<(&'static str, CellWidth, SgrStyle)>;

fn text(characters: &'static str, style: SgrStyle) -> Row {
    // Each character of an ASCII string is one cell.
    (0..characters.len())
        .map(|index| (&characters[index..=index], CellWidth::Narrow, style))
        .collect()
}

struct Harness {
    grid: FontGrid,
    builder: CellBuilder,
    cells: TerminalCells,
    colors: ScreenColors,
    rows: Vec<Row>,
    columns: u16,
    filled: RefCell<Vec<u16>>,
}

impl Harness {
    fn new(columns: u16, rows: Vec<Row>) -> Option<Self> {
        let size = FontSize::new(12.0, 96, 96).ok()?;
        let grid = match FontGrid::new(&FontGridConfig::new(size)) {
            Ok(grid) => grid,
            Err(error) => {
                eprintln!("skipping: no font for the cell tests: {error}");
                return None;
            }
        };
        let settings = CellSettings {
            selection_background: Some(TerminalColor::Rgb(SELECTION_BACKGROUND)),
            selection_foreground: Some(TerminalColor::Rgb(SELECTION_FOREGROUND)),
            cursor_text: Some(TerminalColor::Rgb(BACKGROUND)),
            ..CellSettings::default()
        };
        Some(Self {
            grid,
            builder: CellBuilder::new(settings, Shaper::new(&[])),
            cells: TerminalCells::new(),
            colors: colors(),
            rows,
            columns,
            filled: RefCell::default(),
        })
    }

    fn rebuild(&mut self, cursor: ScreenCursor, damaged: &[u16]) -> RebuildSummary {
        self.rebuild_with(cursor, damaged, true, true)
    }

    fn rebuild_with(
        &mut self,
        cursor: ScreenCursor,
        damaged: &[u16],
        focused: bool,
        cursor_blink_visible: bool,
    ) -> RebuildSummary {
        self.filled.borrow_mut().clear();
        let screen = ScreenState {
            columns: self.columns,
            rows: u16::try_from(self.rows.len()).unwrap_or(u16::MAX),
            colors: &self.colors,
            cursor,
            fully_damaged: false,
            focused,
            cursor_blink_visible,
        };
        let rows = &self.rows;
        let filled = &self.filled;
        self.cells.rebuild(
            &mut self.builder,
            &mut self.grid,
            &screen,
            damaged.iter().copied(),
            |y, input| {
                filled.borrow_mut().push(y);
                for (text, width, style) in &rows[usize::from(y)] {
                    input.push_cell(text, *width, *style);
                }
            },
        )
    }

    fn background(&self, column: usize, row: usize) -> [u8; 4] {
        self.cells.backgrounds()[row * usize::from(self.columns) + column]
    }

    fn row_instances(&self, row: usize) -> &[CellText] {
        &self.cells.foreground_lists()[row + 1]
    }

    fn glyphs_at(&self, column: u16, row: u16) -> Vec<CellText> {
        self.row_instances(usize::from(row))
            .iter()
            .filter(|instance| instance.grid_position == [column, row])
            .copied()
            .collect()
    }

    fn cursor_lists(&self) -> (&[CellText], &[CellText]) {
        let lists = self.cells.foreground_lists();
        (&lists[0], &lists[lists.len() - 1])
    }
}

fn hidden_cursor() -> ScreenCursor {
    ScreenCursor::default()
}

fn cursor_at(column: u16, row: u16, shape: CursorShape) -> ScreenCursor {
    ScreenCursor {
        position: Some(CellPosition { column, row }),
        visible: true,
        blinking: false,
        shape,
        color: Some(CURSOR),
        cell_style: SgrStyle::default(),
        cell_width: CellWidth::Narrow,
    }
}

fn style(foreground: CellColor, background: CellColor, attributes: SgrAttributes) -> SgrStyle {
    SgrStyle {
        foreground,
        background,
        attributes,
        ..SgrStyle::default()
    }
}

#[test]
fn colors_resolve_defaults_palette_entries_and_direct_colors() {
    let mut row = text("a", SgrStyle::default());
    row.extend(text(
        "b",
        style(
            CellColor::Palette(1),
            CellColor::Palette(1),
            SgrAttributes::empty(),
        ),
    ));
    row.extend(text(
        "c",
        style(
            CellColor::Default,
            CellColor::Rgb(TRUE_BLUE),
            SgrAttributes::empty(),
        ),
    ));
    let Some(mut harness) = Harness::new(3, vec![row]) else {
        return;
    };
    harness.rebuild(hidden_cursor(), &[]);

    // A default background draws nothing, so the surface color shows through.
    assert_eq!(harness.background(0, 0)[3], 0);
    assert_eq!(harness.background(1, 0), rgba(RED, 255));
    assert_eq!(harness.background(2, 0), rgba(TRUE_BLUE, 255));
    assert_eq!(harness.glyphs_at(0, 0)[0].color, rgba(FOREGROUND, 255));
    assert_eq!(harness.glyphs_at(1, 0)[0].color, rgba(RED, 255));
    assert_eq!(harness.cells.background(), rgba(BACKGROUND, 255));
}

#[test]
fn inverse_swaps_colors_and_faint_text_is_translucent() {
    let mut row = text(
        "a",
        style(
            CellColor::Default,
            CellColor::Default,
            SgrAttributes::INVERSE,
        ),
    );
    row.extend(text(
        "b",
        style(
            CellColor::Palette(1),
            CellColor::Default,
            SgrAttributes::FAINT,
        ),
    ));
    let Some(mut harness) = Harness::new(2, vec![row]) else {
        return;
    };
    harness.rebuild(hidden_cursor(), &[]);

    assert_eq!(harness.background(0, 0), rgba(FOREGROUND, 255));
    assert_eq!(harness.glyphs_at(0, 0)[0].color, rgba(BACKGROUND, 255));
    assert_eq!(harness.glyphs_at(1, 0)[0].color, rgba(RED, 128));
}

#[test]
fn invisible_cells_draw_only_their_background() {
    let row = text(
        "ab",
        style(
            CellColor::Default,
            CellColor::Palette(1),
            SgrAttributes::INVISIBLE | SgrAttributes::STRIKETHROUGH,
        ),
    );
    let Some(mut harness) = Harness::new(2, vec![row]) else {
        return;
    };
    harness.rebuild(hidden_cursor(), &[]);

    assert_eq!(harness.background(1, 0), rgba(RED, 255));
    assert_eq!(harness.row_instances(0), []);
}

#[test]
fn decorations_layer_underline_below_and_strikethrough_above_the_glyph() {
    let mut underlined = style(
        CellColor::Default,
        CellColor::Default,
        SgrAttributes::STRIKETHROUGH,
    );
    underlined.underline = UnderlineStyle::Double;
    underlined.underline_color = CellColor::Rgb(TRUE_BLUE);
    let Some(mut harness) = Harness::new(1, vec![text("x", underlined)]) else {
        return;
    };
    harness.rebuild(hidden_cursor(), &[]);

    let instances = harness.glyphs_at(0, 0);
    assert_eq!(instances.len(), 3);
    assert_eq!(instances[0].color, rgba(TRUE_BLUE, 255));
    assert_eq!(instances[2].color, rgba(FOREGROUND, 255));
    let metrics = *harness.grid.metrics();
    // Both sprites span the cell; the double underline is three thicknesses tall.
    assert_eq!(instances[0].glyph_size[0], metrics.cell_width);
    assert_eq!(instances[0].glyph_size[1], 3 * metrics.underline_thickness);
    assert_eq!(
        instances[2].glyph_size,
        [metrics.cell_width, metrics.strikethrough_thickness]
    );
}

#[test]
fn selection_takes_the_configured_colors_across_a_wide_character() {
    let mut row = text("a", SgrStyle::default());
    row.push(("漢", CellWidth::Wide, SgrStyle::default()));
    row.push(("", CellWidth::SpacerTail, SgrStyle::default()));
    row.extend(text("b", SgrStyle::default()));
    let Some(mut harness) = Harness::new(4, vec![row.clone(), row]) else {
        return;
    };
    harness.rebuild(hidden_cursor(), &[]);
    // Select the wide character on row 1 only.
    let screen_rows = harness.rows.clone();
    let colors = harness.colors.clone();
    let screen = ScreenState {
        columns: 4,
        rows: 2,
        colors: &colors,
        cursor: hidden_cursor(),
        fully_damaged: false,
        focused: true,
        cursor_blink_visible: true,
    };
    harness.cells.rebuild(
        &mut harness.builder,
        &mut harness.grid,
        &screen,
        [1],
        |y, input| {
            for (text, width, style) in &screen_rows[usize::from(y)] {
                input.push_cell(text, *width, *style);
            }
            input.select_columns(Some(1..=1));
        },
    );

    assert_eq!(harness.background(1, 1), rgba(SELECTION_BACKGROUND, 255));
    assert_eq!(harness.background(2, 1), rgba(SELECTION_BACKGROUND, 255));
    assert_eq!(harness.background(3, 1)[3], 0);
    assert_eq!(harness.background(1, 0)[3], 0);
    assert_eq!(
        harness.glyphs_at(1, 1)[0].color,
        rgba(SELECTION_FOREGROUND, 255)
    );
    // The wide glyph is wider than one cell.
    assert!(harness.glyphs_at(1, 1)[0].glyph_size[0] > harness.grid.metrics().cell_width);
}

#[test]
fn block_cursor_draws_beneath_the_text_and_recolors_its_cell() {
    let Some(mut harness) = Harness::new(3, vec![text("abc", SgrStyle::default())]) else {
        return;
    };
    harness.rebuild(cursor_at(1, 0, CursorShape::Block), &[]);

    let (block, others) = harness.cursor_lists();
    assert_eq!(block.len(), 1);
    assert_eq!(others, []);
    assert_eq!(block[0].grid_position, [1, 0]);
    assert_eq!(block[0].flags, CellText::IS_CURSOR_GLYPH);
    assert_eq!(block[0].color, rgba(CURSOR, 255));
    let metrics = *harness.grid.metrics();
    assert_eq!(
        block[0].glyph_size,
        [metrics.cell_width, metrics.cell_height]
    );
    let cursor = harness.cells.cursor();
    assert_eq!(cursor.position, [1, 0]);
    assert_eq!(cursor.color, rgba(BACKGROUND, 255));
    assert!(!cursor.wide);
}

#[test]
fn other_cursor_shapes_draw_above_the_text() {
    let Some(mut harness) = Harness::new(3, vec![text("abc", SgrStyle::default())]) else {
        return;
    };
    let metrics = *harness.grid.metrics();
    for (shape, width) in [
        (CursorShape::Bar, metrics.cursor_thickness),
        (CursorShape::Underline, metrics.cell_width),
        (CursorShape::BlockHollow, metrics.cell_width),
    ] {
        harness.rebuild(cursor_at(2, 0, shape), &[]);
        let (block, others) = harness.cursor_lists();
        assert_eq!(block, [], "{shape:?}");
        assert_eq!(others.len(), 1, "{shape:?}");
        assert_eq!(others[0].glyph_size[0], width, "{shape:?}");
        assert_eq!(harness.cells.cursor().position, [u16::MAX, u16::MAX]);
    }
}

#[test]
fn unfocused_cursor_is_hollow_and_a_blinking_cursor_hides_in_its_off_phase() {
    let Some(mut harness) = Harness::new(3, vec![text("abc", SgrStyle::default())]) else {
        return;
    };
    let metrics = *harness.grid.metrics();
    harness.rebuild_with(cursor_at(0, 0, CursorShape::Bar), &[], false, false);
    let (_, others) = harness.cursor_lists();
    assert_eq!(
        others[0].glyph_size,
        [metrics.cell_width, metrics.cell_height]
    );

    let blinking = ScreenCursor {
        blinking: true,
        ..cursor_at(0, 0, CursorShape::Block)
    };
    harness.rebuild_with(blinking, &[], true, false);
    assert_eq!(harness.cursor_lists(), (&[][..], &[][..]));
    harness.rebuild_with(blinking, &[], true, true);
    assert_eq!(harness.cursor_lists().0.len(), 1);

    let hidden = ScreenCursor {
        visible: false,
        ..cursor_at(0, 0, CursorShape::Block)
    };
    harness.rebuild(hidden, &[]);
    assert_eq!(harness.cursor_lists(), (&[][..], &[][..]));
}

#[test]
fn cursor_on_a_wide_spacer_covers_the_whole_character() {
    let mut row = text("a", SgrStyle::default());
    row.push(("漢", CellWidth::Wide, SgrStyle::default()));
    row.push(("", CellWidth::SpacerTail, SgrStyle::default()));
    let Some(mut harness) = Harness::new(3, vec![row]) else {
        return;
    };
    let cursor = ScreenCursor {
        cell_width: CellWidth::SpacerTail,
        ..cursor_at(2, 0, CursorShape::Block)
    };
    harness.rebuild(cursor, &[]);

    let (block, _) = harness.cursor_lists();
    assert_eq!(block[0].grid_position, [1, 0]);
    assert_eq!(
        block[0].glyph_size[0],
        2 * harness.grid.metrics().cell_width
    );
    assert_eq!(harness.cells.cursor().position, [1, 0]);
    assert!(harness.cells.cursor().wide);
}

#[test]
fn rebuilds_only_damaged_rows_until_the_settings_change() {
    let rows = vec![
        text("one", SgrStyle::default()),
        text("two", SgrStyle::default()),
        text("six", SgrStyle::default()),
    ];
    let Some(mut harness) = Harness::new(3, rows) else {
        return;
    };
    let first = harness.rebuild(hidden_cursor(), &[]);
    assert_eq!(
        first,
        RebuildSummary {
            rows_rebuilt: 3,
            full: true
        }
    );
    assert_eq!(*harness.filled.borrow(), [0, 1, 2]);
    let untouched = harness.row_instances(0).to_vec();

    harness.rows[1] = text(
        "TWO",
        style(
            CellColor::Palette(1),
            CellColor::Default,
            SgrAttributes::empty(),
        ),
    );
    let partial = harness.rebuild(hidden_cursor(), &[1, 7]);
    assert_eq!(
        partial,
        RebuildSummary {
            rows_rebuilt: 1,
            full: false
        }
    );
    assert_eq!(*harness.filled.borrow(), [1]);
    assert_eq!(harness.row_instances(0), untouched.as_slice());
    assert_eq!(harness.glyphs_at(0, 1)[0].color, rgba(RED, 255));

    let settings = CellSettings {
        background_opacity: BackgroundOpacity::try_new(0.75).unwrap_or(BackgroundOpacity::OPAQUE),
        ..harness.builder.settings().clone()
    };
    harness.builder.set_settings(settings);
    let after_settings = harness.rebuild(hidden_cursor(), &[]);
    assert!(after_settings.full);
    assert_eq!(harness.cells.background(), rgba(BACKGROUND, 191));
}

#[test]
fn a_resized_grid_rebuilds_every_row() {
    let Some(mut harness) = Harness::new(3, vec![text("abc", SgrStyle::default())]) else {
        return;
    };
    harness.rebuild(hidden_cursor(), &[]);
    harness.columns = 2;
    harness.rows.push(text("de", SgrStyle::default()));
    let summary = harness.rebuild(hidden_cursor(), &[]);
    assert_eq!(
        summary,
        RebuildSummary {
            rows_rebuilt: 2,
            full: true
        }
    );
    assert_eq!(harness.cells.grid_size(), [2, 2]);
    assert_eq!(harness.cells.foreground_lists().len(), 4);
    // The first row keeps only the cells that still fit.
    assert_eq!(harness.row_instances(0).len(), 2);
}
