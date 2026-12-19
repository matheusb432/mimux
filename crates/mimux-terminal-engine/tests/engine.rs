//! Headless engine behavior over invented VT fixtures.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use std::{
    num::{NonZeroU16, NonZeroU32},
    time::{Duration, Instant},
};

use mimux_terminal_engine::{
    CellColor, CellPixelSize, CellStyle, CellWidth, ClipboardDestination, ClipboardWrite,
    CursorShape, EngineError, EngineOptions, FocusChange, FrameDamage, GridSize, Key, KeyAction,
    KeyInput, Modifiers, MouseAction, MouseButton, MouseInput, Padding, RenderFrame, Rgb,
    ScreenPosition, SearchMatch, SearchQuery, SelectionShape, StyleFlags, SurfaceLayout,
    SurfacePoint, TerminalDefaults, TerminalEngine, TerminalEvent, UnderlineStyle,
    ViewportPosition,
};

const CELL_WIDTH_PX: u32 = 10;
const CELL_HEIGHT_PX: u32 = 20;

fn layout(columns: u16, rows: u16) -> SurfaceLayout {
    SurfaceLayout {
        grid: GridSize::new(
            NonZeroU16::new(columns).unwrap(),
            NonZeroU16::new(rows).unwrap(),
        ),
        cell: CellPixelSize::new(
            NonZeroU32::new(CELL_WIDTH_PX).unwrap(),
            NonZeroU32::new(CELL_HEIGHT_PX).unwrap(),
        ),
        padding: Padding::default(),
    }
}

fn engine(columns: u16, rows: u16) -> TerminalEngine {
    TerminalEngine::new(EngineOptions {
        layout: layout(columns, rows),
        scrollback_bytes_max: 1_000_000,
    })
    .unwrap()
}

fn rendered(engine: &mut TerminalEngine) -> RenderFrame {
    let mut frame = RenderFrame::default();
    engine.update_frame(&mut frame).unwrap();
    frame
}

fn row_texts(frame: &RenderFrame) -> Vec<String> {
    frame
        .rows()
        .iter()
        .map(|row| row.text().trim_end().to_owned())
        .collect()
}

#[test]
fn render_frame_carries_text_styles_colors_and_cursor() {
    let mut engine = engine(12, 3);
    engine.feed(b"plain \x1b[1;4:3;31mred\x1b[0m\r\n\x1b[38;2;1;2;3;44mrgb\x1b[0m\x1b[3 q");

    let frame = rendered(&mut engine);

    assert_eq!(row_texts(&frame), ["plain red", "rgb", ""]);
    let first = &frame.rows()[0];
    let red = first.cell(6).unwrap();
    assert_eq!(red.text(), "r");
    assert_eq!(red.style().foreground, CellColor::Palette(1));
    assert_eq!(red.style().underline, UnderlineStyle::Curly);
    assert!(red.style().flags.contains(StyleFlags::BOLD));
    assert_eq!(first.cell(0).unwrap().style(), CellStyle::default());
    let rgb = frame.rows()[1].cell(0).unwrap().style();
    assert_eq!(
        rgb.foreground,
        CellColor::Rgb(Rgb {
            red: 1,
            green: 2,
            blue: 3
        })
    );
    assert_eq!(rgb.background, CellColor::Palette(4));
    let cursor = frame.cursor();
    assert_eq!(
        cursor.position,
        Some(ViewportPosition { column: 3, row: 1 })
    );
    assert_eq!(cursor.shape, CursorShape::Underline);
}

#[test]
fn frame_copy_keeps_style_boundaries_aligned_with_wide_and_blank_cells() {
    let mut engine = engine(7, 2);
    engine.feed("ab界\x1b[31mxy\x1b[0m".as_bytes());
    let mut shared = rendered(&mut engine);
    let mut copy = RenderFrame::default();
    copy.take_changes_from(&mut shared);
    let row = &copy.rows()[0];
    let default = CellColor::Default;
    let red = CellColor::Palette(1);
    let cells = row.cells().collect::<Vec<_>>();
    assert_eq!(
        cells
            .iter()
            .map(|cell| (cell.text(), cell.style().foreground))
            .collect::<Vec<_>>(),
        [
            ("a", default),
            ("b", default),
            ("界", default),
            ("", default),
            ("x", red),
            ("y", red),
            ("", default)
        ]
    );
    for (column, cell) in cells.iter().enumerate() {
        assert_eq!(row.cell(column), Some(*cell));
    }
    assert_eq!(row.cell(7), None);
}

#[test]
fn configured_defaults_color_the_frame_until_a_program_overrides_them() {
    let rgb = |red, green, blue| Rgb { red, green, blue };
    let mut palette = Box::new([None; 256]);
    palette[1] = Some(rgb(0xaa, 0x10, 0x20));
    let mut engine = engine(8, 2);
    engine
        .set_defaults(&TerminalDefaults {
            foreground: rgb(0xd0, 0xd4, 0xd8),
            background: rgb(0x10, 0x14, 0x18),
            cursor_color: Some(rgb(0xe8, 0xc0, 0x6a)),
            palette,
            cursor_shape: CursorShape::BlockHollow,
            cursor_blinking: false,
            image_storage_bytes_max: 0,
            clipboard_write_bytes_max: usize::MAX,
        })
        .unwrap();

    let frame = rendered(&mut engine);
    assert_eq!(frame.foreground(), rgb(0xd0, 0xd4, 0xd8));
    assert_eq!(frame.background(), rgb(0x10, 0x14, 0x18));
    assert_eq!(frame.palette()[1], rgb(0xaa, 0x10, 0x20));
    assert_ne!(frame.palette()[2], rgb(0, 0, 0));
    assert_eq!(frame.cursor().shape, CursorShape::BlockHollow);
    assert!(!frame.cursor().blinking);
    assert_eq!(frame.cursor().color, Some(rgb(0xe8, 0xc0, 0x6a)));

    engine.feed(b"\x1b]11;#203040\x07\x1b[6 q");
    let frame = rendered(&mut engine);
    assert_eq!(frame.background(), rgb(0x20, 0x30, 0x40));
    assert_eq!(frame.cursor().shape, CursorShape::Bar);

    engine.feed(b"\x1b]111\x07\x1b[0 q");
    let frame = rendered(&mut engine);
    assert_eq!(frame.background(), rgb(0x10, 0x14, 0x18));
    assert_eq!(frame.cursor().shape, CursorShape::BlockHollow);
}

#[test]
fn frame_updates_copy_only_changed_rows_and_accumulate_damage() {
    let mut engine = engine(10, 4);
    // The cursor parks on the last row, which the later writes damage anyway.
    engine.feed(b"one\r\ntwo\r\nthree\r\n");
    let mut frame = RenderFrame::default();

    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Full);
    frame.clear_damage();
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert_eq!(frame.damaged_rows().count(), 0);

    engine.feed(b"\x1b[2;1HTWO");
    assert_eq!(
        engine.update_frame(&mut frame).unwrap(),
        FrameDamage::Partial
    );
    engine.feed(b"\x1b[4;1Hfour");
    engine.update_frame(&mut frame).unwrap();

    assert_eq!(frame.damaged_rows().collect::<Vec<_>>(), [1, 3]);
    assert_eq!(row_texts(&frame), ["one", "TWO", "three", "four"]);
}

#[test]
fn a_copy_takes_only_the_changed_rows_and_keeps_their_damage_until_cleared() {
    let mut engine = engine(10, 4);
    engine.feed(b"one\r\ntwo\r\nthree\r\n");
    let mut shared = RenderFrame::default();
    let mut copy = RenderFrame::default();
    engine.update_frame(&mut shared).unwrap();

    copy.take_changes_from(&mut shared);
    assert!(copy.is_fully_damaged());
    assert_eq!(row_texts(&copy), ["one", "two", "three", ""]);
    assert_eq!(shared.damaged_rows().count(), 0);
    copy.clear_damage();

    engine.feed(b"\x1b[2;1HTWO");
    engine.update_frame(&mut shared).unwrap();
    copy.take_changes_from(&mut shared);
    engine.feed(b"\x1b[4;1Hfour");
    engine.update_frame(&mut shared).unwrap();
    copy.take_changes_from(&mut shared);

    assert_eq!(copy.damaged_rows().collect::<Vec<_>>(), [1, 3]);
    assert_eq!(row_texts(&copy), ["one", "TWO", "three", "four"]);
    assert_eq!(copy.cursor(), shared.cursor());
    assert_eq!(shared.damaged_rows().count(), 0);
}

#[test]
fn moving_only_the_cursor_updates_the_frame_without_damaging_rows() {
    let mut engine = engine(20, 2);
    engine.feed(b"$ echo typo");
    let mut frame = RenderFrame::default();
    engine.update_frame(&mut frame).unwrap();
    frame.clear_damage();

    // A line editor moves left with backspaces or CUB, changing no cell.
    engine.feed(b"\x08\x08\x1b[D");
    assert_eq!(
        engine.update_frame(&mut frame).unwrap(),
        FrameDamage::Partial
    );
    assert_eq!(
        frame.cursor().position,
        Some(ViewportPosition { column: 8, row: 0 })
    );
    assert_eq!(frame.damaged_rows().count(), 0);

    engine.feed(b"\x1b[?25l");
    assert_eq!(
        engine.update_frame(&mut frame).unwrap(),
        FrameDamage::Partial
    );
    assert!(!frame.cursor().visible);
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
}

#[test]
fn resizing_reflows_soft_wrapped_lines() {
    let mut engine = engine(10, 4);
    engine.feed(b"abcdefgh\r\nnext");

    engine.resize(layout(5, 4)).unwrap();
    let mut frame = rendered(&mut engine);
    assert_eq!(row_texts(&frame), ["abcde", "fgh", "next", ""]);

    engine.resize(layout(10, 4)).unwrap();
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Full);
    assert_eq!(row_texts(&frame), ["abcdefgh", "next", "", ""]);
}

#[test]
fn graphemes_take_ghostty_widths() {
    let mut engine = engine(12, 3);
    engine.feed("中a\r\n👨\u{200d}👩\u{200d}👧b\r\ne\u{301}c".as_bytes());

    let frame = rendered(&mut engine);

    let widths_and_text = |row: usize| {
        let row = &frame.rows()[row];
        row.cells()
            .take(3)
            .map(|cell| (cell.width(), cell.text().to_owned()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        widths_and_text(0),
        [
            (CellWidth::Wide, "中".to_owned()),
            (CellWidth::SpacerTail, String::new()),
            (CellWidth::Narrow, "a".to_owned()),
        ]
    );
    assert_eq!(
        widths_and_text(1),
        [
            (CellWidth::Wide, "👨\u{200d}👩\u{200d}👧".to_owned()),
            (CellWidth::SpacerTail, String::new()),
            (CellWidth::Narrow, "b".to_owned()),
        ]
    );
    assert_eq!(
        widths_and_text(2)[..2],
        [
            (CellWidth::Narrow, "e\u{301}".to_owned()),
            (CellWidth::Narrow, "c".to_owned()),
        ]
    );
}

fn key(key: Key, modifiers: Modifiers, text: Option<&str>, unshifted: Option<char>) -> KeyInput {
    KeyInput {
        modifiers,
        text: text.map(str::to_owned),
        unshifted,
        ..KeyInput::press(key)
    }
}

#[test]
fn keys_encode_with_legacy_and_kitty_protocols() {
    let mut engine = engine(10, 2);
    let escape = KeyInput::press(Key::Escape);
    let control_a = key(Key::A, Modifiers::CONTROL, None, Some('a'));
    let up = KeyInput::press(Key::ArrowUp);

    assert_eq!(engine.encode_key(&escape).unwrap(), b"\x1b");
    assert_eq!(engine.encode_key(&control_a).unwrap(), b"\x01");
    assert_eq!(engine.encode_key(&up).unwrap(), b"\x1b[A");
    engine.feed(b"\x1b[?1h");
    assert_eq!(engine.encode_key(&up).unwrap(), b"\x1bOA");

    // Disambiguate escape codes.
    engine.feed(b"\x1b[>1u");
    assert_eq!(engine.encode_key(&escape).unwrap(), b"\x1b[27u");
    assert_eq!(engine.encode_key(&control_a).unwrap(), b"\x1b[97;5u");
    let enter = key(Key::Enter, Modifiers::empty(), Some("\r"), None);
    assert_eq!(engine.encode_key(&enter).unwrap(), b"\r");

    // Also report event types.
    engine.feed(b"\x1b[=3;1u");
    let release = KeyInput {
        action: KeyAction::Release,
        ..key(Key::A, Modifiers::empty(), None, Some('a'))
    };
    assert_eq!(engine.encode_key(&release).unwrap(), b"\x1b[97;1:3u");
}

#[test]
fn program_requests_become_events() {
    let mut engine = engine(10, 2);

    let events = engine
        .feed(b"\x1b]2;build\x07\x07\x1b]7;file://host/tmp\x1b\\\x1b]52;c;aGVsbG8=\x07\x1b[c");

    assert_eq!(
        events,
        [
            TerminalEvent::TitleChanged("build".to_owned()),
            TerminalEvent::Bell,
            TerminalEvent::WorkingDirectoryChanged("file://host/tmp".to_owned()),
            TerminalEvent::ClipboardWrite(ClipboardWrite {
                destination: ClipboardDestination::Standard,
                text: Some("hello".to_owned()),
            }),
            TerminalEvent::Reply(b"\x1b[?62;22;52c".to_vec()),
        ]
    );
    assert_eq!(engine.title().unwrap(), "build");
}

#[test]
fn visibility_reports_follow_the_view_once_a_program_asks_for_them() {
    const SHOWN: &[u8] = b"\x1b[?999;1n";
    const HIDDEN: &[u8] = b"\x1b[?999;2n";
    let reply = |bytes: &[u8]| vec![TerminalEvent::Reply(bytes.to_vec())];
    let mut engine = engine(10, 2);

    assert_eq!(engine.set_visible(false).unwrap(), [], "mode 2033 is off");
    assert_eq!(engine.feed(b"\x1b[?998n"), reply(HIDDEN));
    assert_eq!(engine.feed(b"\x1b[?2033h"), reply(HIDDEN));
    assert_eq!(engine.set_visible(true).unwrap(), reply(SHOWN));
    assert_eq!(engine.set_visible(true).unwrap(), [], "unchanged");

    engine.feed(b"\x1bc");
    assert_eq!(
        engine.feed(b"\x1b[?2033h"),
        reply(SHOWN),
        "a full reset keeps the view's visibility"
    );
    engine.feed(b"\x1b[?2033l");
    assert_eq!(engine.set_visible(false).unwrap(), []);
}

#[test]
fn kitty_clipboard_writes_stop_at_the_configured_limit() {
    const WRITE_HELLO: &[u8] = b"\x1b]5522;type=write:id=w\x1b\\\
        \x1b]5522;type=wdata:mime=dGV4dC9wbGFpbg==;aGVsbG8=\x1b\\\
        \x1b]5522;type=wdata\x1b\\";
    let mut engine = engine(10, 2);
    let mut defaults = TerminalDefaults {
        foreground: Rgb::default(),
        background: Rgb::default(),
        cursor_color: None,
        palette: Box::new([None; 256]),
        cursor_shape: CursorShape::Block,
        cursor_blinking: true,
        image_storage_bytes_max: 0,
        clipboard_write_bytes_max: 4,
    };
    engine.set_defaults(&defaults).unwrap();

    assert_eq!(
        engine.feed(WRITE_HELLO),
        [TerminalEvent::Reply(
            b"\x1b]5522;type=write:status=EFBIG:id=w\x1b\\".to_vec()
        )]
    );

    defaults.clipboard_write_bytes_max = 5;
    engine.set_defaults(&defaults).unwrap();
    assert_eq!(
        engine.feed(WRITE_HELLO),
        [
            TerminalEvent::ClipboardWrite(ClipboardWrite {
                destination: ClipboardDestination::Standard,
                text: Some("hello".to_owned()),
            }),
            TerminalEvent::Reply(b"\x1b]5522;type=write:status=DONE:id=w\x1b\\".to_vec()),
        ]
    );
}

#[test]
fn selections_install_into_the_frame_and_copy_text() {
    let mut engine = engine(12, 3);
    engine.feed(b"alpha beta\r\ngamma");

    assert!(
        engine
            .select_word(ViewportPosition { column: 7, row: 0 })
            .unwrap()
    );
    let frame = rendered(&mut engine);
    assert_eq!(frame.rows()[0].selected_columns(), Some(6..=9));
    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("beta"));

    engine
        .select_viewport_range(
            ViewportPosition { column: 2, row: 0 },
            ViewportPosition { column: 1, row: 1 },
            SelectionShape::Linear,
        )
        .unwrap();
    assert_eq!(
        engine.selection_text().unwrap().as_deref(),
        Some("pha beta\nga")
    );

    engine.clear_selection().unwrap();
    assert_eq!(engine.selection_text().unwrap(), None);
    assert!(matches!(
        engine.select_word(ViewportPosition { column: 12, row: 0 }),
        Err(EngineError::OutsideViewport { .. })
    ));
}

#[test]
fn search_finds_matches_in_scrollback_across_wraps_and_wide_cells() {
    let mut engine = engine(6, 2);
    engine.feed("needle\r\n中needle\r\nhay\r\nxneedle".as_bytes());
    let query = SearchQuery::new("needle".to_owned()).unwrap();

    let matches = engine.search(&query, 10).unwrap();

    let at = |row, column| ScreenPosition { row, column };
    assert_eq!(
        matches,
        [
            SearchMatch {
                start: at(0, 0),
                end: at(0, 5),
            },
            SearchMatch {
                start: at(1, 2),
                end: at(2, 1),
            },
            SearchMatch {
                start: at(4, 1),
                end: at(5, 0),
            },
        ]
    );
    assert_eq!(engine.search(&query, 0).unwrap(), Vec::<SearchMatch>::new());
    assert_eq!(engine.search(&query, 1).unwrap().len(), 1);
    assert_eq!(SearchQuery::new(String::new()), None);

    engine
        .select_screen_range(matches[1].start, matches[1].end)
        .unwrap();
    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("needle"));
}

#[test]
fn focus_and_paste_follow_program_modes() {
    let mut engine = engine(10, 2);

    assert_eq!(engine.encode_focus(FocusChange::Gained).unwrap(), b"");
    assert_eq!(engine.encode_paste("ls\n").unwrap(), b"ls\r");

    engine.feed(b"\x1b[?1004h\x1b[?2004h");
    assert_eq!(engine.encode_focus(FocusChange::Lost).unwrap(), b"\x1b[O");
    assert_eq!(engine.encode_paste("ls").unwrap(), b"\x1b[200~ls\x1b[201~");
}

#[test]
fn mouse_events_encode_only_when_the_program_tracks_them() {
    let mut engine = engine(10, 4);
    let press = MouseInput {
        action: MouseAction::Press,
        button: Some(MouseButton::Left),
        modifiers: Modifiers::empty(),
        position: SurfacePoint { x: 25.0, y: 30.0 },
    };

    assert_eq!(engine.encode_mouse(&press).unwrap(), b"");

    engine.feed(b"\x1b[?1000h\x1b[?1006h");
    assert_eq!(engine.encode_mouse(&press).unwrap(), b"\x1b[<0;3;2M");
    let wheel = MouseInput {
        button: Some(MouseButton::WheelDown),
        ..press
    };
    assert_eq!(engine.encode_mouse(&wheel).unwrap(), b"\x1b[<65;3;2M");
}

#[test]
fn output_that_rewrites_the_selected_text_drops_the_selection() {
    let mut engine = engine(12, 3);
    engine.feed(b"alpha beta\r\ngamma\r\ndelta\r\n$ ");
    assert!(
        engine
            .select_word(ViewportPosition { column: 1, row: 0 })
            .unwrap()
    );
    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("gamma"));
    // Scrolling keeps the selected text, so the selection follows it into history.
    engine.feed(b"\r\nepsilon\r\n$ ");
    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("gamma"));

    // What `clear` writes: home, erase the screen, then erase the scrollback.
    engine.feed(b"\x1b[H\x1b[2J\x1b[3J$ ");

    let frame = rendered(&mut engine);
    assert!(
        frame
            .rows()
            .iter()
            .all(|row| row.selected_columns().is_none()),
        "selection drawn after clear"
    );
    assert_eq!(engine.selection_text().unwrap(), None);
}

const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
const SYNC_END: &[u8] = b"\x1b[?2026l";

fn cursor_at(frame: &RenderFrame) -> Option<(u16, u16)> {
    frame
        .cursor()
        .position
        .map(|position| (position.column, position.row))
}

#[test]
fn an_update_split_across_reads_publishes_only_its_finished_screen() {
    let mut engine = engine(8, 3);
    engine.feed(b"old$ ");
    let mut frame = rendered(&mut engine);
    assert_eq!(cursor_at(&frame), Some((5, 0)));

    engine.feed(&[SYNC_BEGIN, b"\x1b[2J\x1b[Hne".as_slice()].concat());
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    engine.feed(b"w\r\n");
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert_eq!(row_texts(&frame), ["old$", "", ""]);
    assert_eq!(
        cursor_at(&frame),
        Some((5, 0)),
        "the cursor stays put while the program draws"
    );

    engine.feed(&[b"$ ".as_slice(), SYNC_END].concat());
    assert_ne!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert_eq!(row_texts(&frame), ["new", "$", ""]);
    assert_eq!(cursor_at(&frame), Some((2, 1)));
}

#[test]
fn a_hold_keeps_the_screen_the_program_left_when_it_began() {
    let mut engine = engine(8, 3);
    let mut frame = rendered(&mut engine);

    engine.feed(&[b"first".as_slice(), SYNC_BEGIN, b"\r\nsec"].concat());
    assert_ne!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert_eq!(row_texts(&frame), ["first", "", ""]);
    assert_eq!(cursor_at(&frame), Some((5, 0)));
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);

    // A hold that ends and a next one that begins between two updates still show the finished
    // screen between them.
    engine.feed(&[b"ond".as_slice(), SYNC_END, SYNC_BEGIN, b"\r\nthi"].concat());
    assert_ne!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert_eq!(row_texts(&frame), ["first", "second", ""]);
    assert_eq!(cursor_at(&frame), Some((6, 1)));
}

#[test]
fn an_unterminated_hold_ends_at_its_bound() {
    let mut engine = engine(8, 3);
    let mut frame = rendered(&mut engine);
    assert_eq!(engine.frame_due(), None);

    let began_after = Instant::now();
    engine.feed(&[SYNC_BEGIN, b"partial".as_slice()].concat());
    let began_before = Instant::now();
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    let due = engine.frame_due().unwrap();
    let bound = Duration::from_secs(1);
    assert!(began_after + bound <= due && due <= began_before + bound);

    assert!(
        !engine
            .end_expired_render_hold(due.checked_sub(Duration::from_millis(1)).unwrap())
            .unwrap()
    );
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert!(engine.end_expired_render_hold(due).unwrap());
    assert_ne!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert_eq!(row_texts(&frame), ["partial", "", ""]);
    assert_eq!(engine.frame_due(), None);

    // The program's late end is no hold's end, and its next begin holds again.
    engine.feed(&[b"!".as_slice(), SYNC_END].concat());
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(row_texts(&frame), ["partial!", "", ""]);
    engine.feed(&[SYNC_BEGIN, b"?".as_slice()].concat());
    assert_eq!(engine.update_frame(&mut frame).unwrap(), FrameDamage::Clean);
    assert!(engine.frame_due().is_some());
}

#[test]
fn a_resize_or_full_reset_ends_a_hold() {
    let mut engine = engine(8, 3);
    let mut frame = rendered(&mut engine);

    engine.feed(&[SYNC_BEGIN, b"partial".as_slice()].concat());
    engine.resize(layout(9, 3)).unwrap();
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(row_texts(&frame), ["partial", "", ""]);
    assert_eq!(engine.frame_due(), None);

    engine.feed(&[SYNC_BEGIN, b"\x1bcafter".as_slice()].concat());
    engine.update_frame(&mut frame).unwrap();
    assert_eq!(row_texts(&frame), ["after", "", ""]);
    assert_eq!(engine.frame_due(), None);
}
