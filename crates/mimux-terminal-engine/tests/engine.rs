//! Headless engine behavior over invented VT fixtures.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use std::num::{NonZeroU16, NonZeroU32};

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
    let red = first.cells()[6];
    assert_eq!(first.cell_text(&red), "r");
    assert_eq!(red.style().foreground, CellColor::Palette(1));
    assert_eq!(red.style().underline, UnderlineStyle::Curly);
    assert!(red.style().flags.contains(StyleFlags::BOLD));
    assert_eq!(first.cells()[0].style(), CellStyle::default());
    let rgb = frame.rows()[1].cells()[0].style();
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
            .iter()
            .take(3)
            .map(|cell| (cell.width(), row.cell_text(cell).to_owned()))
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
