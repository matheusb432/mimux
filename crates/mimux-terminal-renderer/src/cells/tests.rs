//! Cell building over the host's default monospace font; each test skips with a message when
//! fontconfig offers no font at all.

use std::{cell::RefCell, ops::RangeInclusive};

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
    selected_columns: Option<RangeInclusive<u16>>,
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
            selected_columns: None,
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
        let selected_columns = &self.selected_columns;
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
                input.select_columns(selected_columns.clone());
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
fn discarded_frame_rebuilds_without_damage_and_keeps_image_ownership() {
    let Some(mut harness) = Harness::new(3, vec![text("abc", SgrStyle::default())]) else {
        return;
    };
    let cursor = cursor_at(1, 0, CursorShape::Block);
    harness.rebuild(cursor, &[]);
    let identity = harness.cells.identity();
    let upload = harness.cells.upload_key();
    let shader = harness.cells.shader_screen().map(|(_, key)| key);
    let glyphs = harness.cells.foreground_lists().to_vec();
    let backgrounds = harness.cells.backgrounds().to_vec();

    harness.cells.discard_frame();
    assert_eq!(harness.cells.backgrounds.capacity(), 0);
    assert!(
        harness
            .cells
            .foregrounds
            .iter()
            .all(|list| list.capacity() == 0)
    );
    assert!(harness.rebuild(cursor, &[]).full);
    assert_eq!(harness.cells.identity(), identity);
    assert_ne!(harness.cells.upload_key(), upload);
    assert_ne!(harness.cells.shader_screen().map(|(_, key)| key), shader);
    assert_eq!(harness.cells.foreground_lists(), glyphs);
    assert_eq!(harness.cells.backgrounds(), backgrounds);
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
fn a_full_block_fills_its_background_with_its_text_color() {
    let red_on_blue = style(
        CellColor::Palette(1),
        CellColor::Rgb(TRUE_BLUE),
        SgrAttributes::empty(),
    );
    let inverse = SgrStyle {
        attributes: SgrAttributes::INVERSE,
        ..red_on_blue
    };
    let row = vec![
        ("a", CellWidth::Narrow, red_on_blue),
        ("\u{2588}", CellWidth::Narrow, red_on_blue),
        ("a", CellWidth::Narrow, inverse),
        ("\u{2588}", CellWidth::Narrow, inverse),
    ];
    let Some(mut harness) = Harness::new(4, vec![row]) else {
        return;
    };
    harness.rebuild(hidden_cursor(), &[]);

    assert_eq!(harness.background(0, 0), rgba(TRUE_BLUE, 255));
    assert_eq!(harness.background(1, 0), rgba(RED, 255));
    assert_eq!(harness.background(2, 0), rgba(RED, 255));
    assert_eq!(harness.background(3, 0), rgba(TRUE_BLUE, 255));
}

#[test]
fn selection_colors_can_follow_the_cell_and_its_inverse() {
    let red_on_blue = style(
        CellColor::Palette(1),
        CellColor::Rgb(TRUE_BLUE),
        SgrAttributes::empty(),
    );
    let red_on_default = style(
        CellColor::Palette(1),
        CellColor::Default,
        SgrAttributes::empty(),
    );
    let inverse = |style: SgrStyle| SgrStyle {
        attributes: SgrAttributes::INVERSE,
        ..style
    };
    let mut row = text("a", red_on_blue);
    row.extend(text("b", inverse(red_on_blue)));
    row.extend(text("c", red_on_default));
    row.extend(text("d", inverse(red_on_default)));
    let Some(mut harness) = Harness::new(4, vec![row]) else {
        return;
    };
    harness.selected_columns = Some(0..=3);

    // Each column's expected background and text colors.
    for (selection_background, selection_foreground, expected) in [
        (
            TerminalColor::CellForeground,
            TerminalColor::CellBackground,
            [
                (RED, TRUE_BLUE),
                (TRUE_BLUE, RED),
                (RED, BACKGROUND),
                (BACKGROUND, RED),
            ],
        ),
        (
            TerminalColor::CellBackground,
            TerminalColor::CellForeground,
            [
                (TRUE_BLUE, RED),
                (RED, TRUE_BLUE),
                (BACKGROUND, RED),
                (RED, BACKGROUND),
            ],
        ),
    ] {
        let settings = CellSettings {
            selection_background: Some(selection_background),
            selection_foreground: Some(selection_foreground),
            ..harness.builder.settings().clone()
        };
        harness.builder.set_settings(settings);
        harness.rebuild(hidden_cursor(), &[]);
        for (column, (background, text)) in expected.into_iter().enumerate() {
            let case = format!("column {column} under {selection_background:?}");
            assert_eq!(
                harness.background(column, 0),
                rgba(background, 255),
                "{case}"
            );
            let glyph_column = u16::try_from(column).unwrap_or(u16::MAX);
            assert_eq!(
                harness.glyphs_at(glyph_column, 0)[0].color,
                rgba(text, 255),
                "{case}"
            );
        }
    }
}

#[test]
fn block_cursor_colors_can_follow_the_cell_and_its_inverse() {
    let red_on_blue = style(
        CellColor::Palette(1),
        CellColor::Rgb(TRUE_BLUE),
        SgrAttributes::empty(),
    );
    let red_on_default = style(
        CellColor::Palette(1),
        CellColor::Default,
        SgrAttributes::empty(),
    );
    let inverse = |style: SgrStyle| SgrStyle {
        attributes: SgrAttributes::INVERSE,
        ..style
    };
    let Some(mut harness) = Harness::new(1, vec![text("a", SgrStyle::default())]) else {
        return;
    };
    let follow_cell = |cell_style| ScreenCursor {
        color: None,
        cell_style,
        ..cursor_at(0, 0, CursorShape::Block)
    };

    for (cursor_color, cursor_text, cell_style, expected_block, expected_text) in [
        (
            TerminalColor::CellForeground,
            TerminalColor::CellBackground,
            red_on_blue,
            RED,
            TRUE_BLUE,
        ),
        (
            TerminalColor::CellForeground,
            TerminalColor::CellBackground,
            inverse(red_on_blue),
            TRUE_BLUE,
            RED,
        ),
        (
            TerminalColor::CellBackground,
            TerminalColor::CellForeground,
            red_on_default,
            BACKGROUND,
            RED,
        ),
        (
            TerminalColor::CellBackground,
            TerminalColor::CellForeground,
            inverse(red_on_default),
            RED,
            BACKGROUND,
        ),
    ] {
        let settings = CellSettings {
            cursor_color: Some(cursor_color),
            cursor_text: Some(cursor_text),
            ..harness.builder.settings().clone()
        };
        harness.builder.set_settings(settings);
        harness.rebuild(follow_cell(cell_style), &[]);
        let case = format!("{cursor_color:?} over {cell_style:?}");
        assert_eq!(
            harness.cursor_lists().0[0].color,
            rgba(expected_block, 255),
            "{case}"
        );
        assert_eq!(
            harness.cells.cursor().color,
            rgba(expected_text, 255),
            "{case}"
        );
    }

    // The program's cursor color wins over a configured one.
    harness.rebuild(cursor_at(0, 0, CursorShape::Block), &[]);
    assert_eq!(harness.cursor_lists().0[0].color, rgba(CURSOR, 255));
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

#[test]
fn only_a_rebuild_that_changed_the_cells_changes_the_upload_key() {
    let Some(mut harness) = Harness::new(4, vec![text("abcd", SgrStyle::default()); 2]) else {
        return;
    };
    let cursor = cursor_at(1, 0, CursorShape::Block);
    harness.rebuild(cursor, &[]);
    let built = harness.cells.upload_key();

    harness.rebuild(cursor, &[]);
    assert_eq!(harness.cells.upload_key(), built, "nothing damaged");
    harness.rebuild(cursor, &[1]);
    assert_eq!(harness.cells.upload_key(), built, "the same text redrawn");

    harness.rows[1] = text("abcx", SgrStyle::default());
    harness.rebuild(cursor, &[1]);
    let edited = harness.cells.upload_key();
    assert_ne!(edited, built, "a damaged row that changed");
}

#[test]
fn the_cursor_changes_the_upload_key_without_damaged_rows() {
    let Some(mut harness) = Harness::new(4, vec![text("abcd", SgrStyle::default()); 2]) else {
        return;
    };
    let cursor = cursor_at(1, 0, CursorShape::Block);
    harness.rebuild(cursor, &[]);
    let mut seen = vec![harness.cells.upload_key()];
    let mut assert_changed = |harness: &Harness, what: &str| {
        let key = harness.cells.upload_key();
        assert!(!seen.contains(&key), "{what} kept the upload key");
        seen.push(key);
    };

    let moved = ScreenCursor {
        blinking: true,
        ..cursor_at(2, 1, CursorShape::Block)
    };
    harness.rebuild(moved, &[]);
    assert_changed(&harness, "moving");
    harness.rebuild_with(moved, &[], true, false);
    assert_changed(&harness, "a hiding blink");
    harness.rebuild_with(moved, &[], true, true);
    assert_changed(&harness, "a showing blink");
    harness.rebuild_with(moved, &[], false, true);
    assert_changed(&harness, "losing focus");
    harness.rebuild(cursor_at(2, 1, CursorShape::Bar), &[]);
    assert_changed(&harness, "another shape");
}

#[test]
fn a_composition_changes_the_upload_key_only_while_it_changes() {
    let Some(mut harness) = Harness::new(4, vec![text("abcd", SgrStyle::default())]) else {
        return;
    };
    let cursor = cursor_at(1, 0, CursorShape::Block);
    harness.rebuild(cursor, &[]);
    let built = harness.cells.upload_key();
    let composing = Preedit::new(vec![PreeditCell {
        character: 'x',
        wide: false,
    }]);

    harness.cells.set_preedit(composing.as_ref());
    harness.rebuild(cursor, &[]);
    let started = harness.cells.upload_key();
    assert_ne!(started, built);

    harness.rebuild(cursor, &[]);
    assert_eq!(harness.cells.upload_key(), started, "the same composition");

    harness.rebuild(cursor_at(2, 0, CursorShape::Block), &[]);
    let moved = harness.cells.upload_key();
    assert_ne!(moved, started, "the composition follows the cursor");

    harness.cells.set_preedit(None);
    harness.rebuild(cursor_at(2, 0, CursorShape::Block), &[]);
    assert_ne!(harness.cells.upload_key(), moved);
}

#[test]
fn everything_that_replaces_every_row_changes_the_upload_key() {
    let Some(mut harness) = Harness::new(4, vec![text("abcd", SgrStyle::default())]) else {
        return;
    };
    let cursor = cursor_at(1, 0, CursorShape::Block);
    harness.rebuild(cursor, &[]);
    let built = harness.cells.upload_key();

    let size = FontSize::new(12.0, 96, 96).unwrap();
    harness.grid.set_size(size).unwrap();
    assert_ne!(
        harness.rebuild(cursor, &[]).rows_rebuilt,
        0,
        "a cleared atlas rebuilds"
    );
    let rotated = harness.cells.upload_key();
    assert_ne!(rotated, built, "a cleared atlas");

    harness.builder.set_settings(CellSettings::default());
    harness.rebuild(cursor, &[]);
    let settings = harness.cells.upload_key();
    assert_ne!(settings, rotated, "new settings");

    harness.columns = 3;
    harness.rows[0] = text("abc", SgrStyle::default());
    harness.rebuild(cursor, &[]);
    assert_ne!(harness.cells.upload_key(), settings, "another grid size");
}

#[test]
fn only_a_different_picture_changes_the_upload_key() {
    let mut cells = TerminalCells::new();
    let images = |generation: u64, column: i32| TerminalImages {
        placements: vec![crate::images::ImagePlacement {
            image: 1,
            layer: crate::images::ImageLayer::AboveText,
            cell: [column, 0],
            cell_offset: [0, 0],
            size: [8, 8],
            source: [0, 0, 1, 1],
        }],
        pixels: std::collections::HashMap::from([(
            1,
            crate::images::ImagePixels {
                generation,
                width: 1,
                height: 1,
                rgba: std::sync::Arc::from([0_u8; 4]),
            },
        )]),
    };

    cells.set_images(images(1, 0));
    let placed = cells.upload_key();
    cells.set_images(images(1, 0));
    assert_eq!(cells.upload_key(), placed, "the same images in a new frame");
    cells.set_images(images(2, 0));
    let replaced = cells.upload_key();
    assert_ne!(replaced, placed, "new pixels, as a kitty animation shows");
    cells.set_images(images(2, 3));
    let moved = cells.upload_key();
    assert_ne!(moved, replaced, "a moved placement");
    cells.set_images(TerminalImages::default());
    assert_ne!(cells.upload_key(), moved, "no images left");
}
