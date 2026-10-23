//! Keyboard, pointer, and paste behavior against invented program fixtures: a tmux client with
//! mouse mode on and an agent TUI in the style of Claude Code.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use std::{
    num::{NonZeroU16, NonZeroU32},
    time::{Duration, Instant},
};

use mimux_terminal_engine::{
    CellPixelSize, EngineOptions, FocusChange, GridSize, Key, KeyAction, KeyInput, Modifiers,
    MouseAction, MouseButton, MouseInput, Padding, RenderFrame, SelectionAutoscroll, SelectionDrag,
    SelectionPress, SelectionShape, SurfaceLayout, SurfacePoint, TerminalEngine, WheelTarget,
};

const CELL_WIDTH_PX: u32 = 10;
const CELL_HEIGHT_PX: u32 = 20;
const PADDING_PX: u32 = 4;
const REPEAT_INTERVAL: Duration = Duration::from_millis(500);

/// What a tmux client with `mouse on`, `focus-events on`, and a pane that asked for bracketed
/// paste sends its terminal: the alternate screen, SGR button-event mouse tracking, focus
/// reports, bracketed paste, and a status line.
const TMUX_MOUSE_MODE: &[u8] = b"\x1b[?1049h\x1b[?1006h\x1b[?1000h\x1b[?1002h\x1b[?1004h\
\x1b[?2004h\x1b[H\x1b[2Jshell prompt $ \x1b[24;1H\x1b[30;42m[demo] 0:zsh*\x1b[0m\x1b[1;16H";

/// What an agent TUI in the style of Claude Code sends: the kitty keyboard protocol's
/// disambiguate flag, bracketed paste, focus reports, and a prompt box drawn inline.
const AGENT_TUI: &[u8] = b"\x1b[>1u\x1b[?2004h\x1b[?1004h\x1b[?2026h\
\xe2\x95\xad\xe2\x94\x80 prompt\r\n\xe2\x94\x82 > \x1b[?2026l";

fn engine(columns: u16, rows: u16) -> TerminalEngine {
    TerminalEngine::new(EngineOptions {
        layout: SurfaceLayout {
            grid: GridSize::new(
                NonZeroU16::new(columns).unwrap(),
                NonZeroU16::new(rows).unwrap(),
            ),
            cell: CellPixelSize::new(
                NonZeroU32::new(CELL_WIDTH_PX).unwrap(),
                NonZeroU32::new(CELL_HEIGHT_PX).unwrap(),
            ),
            padding: Padding {
                top: PADDING_PX,
                right: PADDING_PX,
                bottom: PADDING_PX,
                left: PADDING_PX,
            },
        },
        scrollback_bytes_max: 1_000_000,
    })
    .unwrap()
}

/// The surface point a fraction `x_fraction` across cell (`column`, `row`).
#[expect(clippy::cast_precision_loss, reason = "small test coordinates")]
fn point(column: u16, row: u16, x_fraction: f32) -> SurfacePoint {
    let cell = |index: u16, size: u32| (PADDING_PX + u32::from(index) * size) as f32;
    SurfacePoint {
        x: cell(column, CELL_WIDTH_PX) + x_fraction * CELL_WIDTH_PX as f32,
        y: cell(row, CELL_HEIGHT_PX) + CELL_HEIGHT_PX as f32 / 2.0,
    }
}

fn mouse(action: MouseAction, button: Option<MouseButton>, at: SurfacePoint) -> MouseInput {
    MouseInput {
        action,
        button,
        modifiers: Modifiers::empty(),
        position: at,
    }
}

fn press(at: SurfacePoint, time: Instant) -> SelectionPress {
    SelectionPress {
        position: at,
        time,
        repeat_interval: REPEAT_INTERVAL,
        triple_click_selects_output: false,
    }
}

fn drag(at: SurfacePoint, shape: SelectionShape) -> SelectionDrag {
    SelectionDrag {
        position: at,
        shape,
    }
}

fn selected_columns(engine: &mut TerminalEngine) -> Vec<Option<(u16, u16)>> {
    let mut frame = RenderFrame::default();
    engine.update_frame(&mut frame).unwrap();
    frame
        .rows()
        .iter()
        .map(|row| {
            row.selected_columns()
                .map(|columns| (*columns.start(), *columns.end()))
        })
        .collect()
}

fn key(key: Key, modifiers: Modifiers, text: Option<&str>, unshifted: Option<char>) -> KeyInput {
    KeyInput {
        modifiers,
        consumed_modifiers: Modifiers::empty(),
        text: text.map(str::to_owned),
        unshifted,
        ..KeyInput::press(key)
    }
}

#[test]
fn tmux_mouse_mode_receives_sgr_button_events_and_wheel_steps() {
    let mut engine = engine(80, 24);
    engine.feed(TMUX_MOUSE_MODE);
    assert!(engine.mouse_tracking().unwrap());
    assert_eq!(engine.wheel_target().unwrap(), WheelTarget::Program);

    let start = point(4, 2, 0.5);
    let left = Some(MouseButton::Left);
    let encode = |engine: &mut TerminalEngine, input| engine.encode_mouse(&input).unwrap();
    assert_eq!(
        encode(&mut engine, mouse(MouseAction::Press, left, start)),
        b"\x1b[<0;5;3M"
    );
    // Button-event tracking reports motion only while a button is held, once per cell.
    assert_eq!(
        encode(
            &mut engine,
            mouse(MouseAction::Motion, left, point(4, 2, 0.9))
        ),
        b""
    );
    assert_eq!(
        encode(
            &mut engine,
            mouse(MouseAction::Motion, left, point(9, 3, 0.5))
        ),
        b"\x1b[<32;10;4M"
    );
    // Dragging past the surface keeps reporting while the button is held.
    let outside = SurfacePoint { x: 2000.0, y: 50.0 };
    assert_eq!(
        encode(&mut engine, mouse(MouseAction::Motion, left, outside)),
        b"\x1b[<32;80;3M"
    );
    assert_eq!(
        encode(
            &mut engine,
            mouse(MouseAction::Release, left, point(9, 3, 0.5))
        ),
        b"\x1b[<0;10;4m"
    );
    assert_eq!(
        encode(
            &mut engine,
            mouse(MouseAction::Motion, None, point(12, 3, 0.5))
        ),
        b""
    );
    assert_eq!(
        encode(
            &mut engine,
            mouse(MouseAction::Press, Some(MouseButton::WheelUp), start)
        ),
        b"\x1b[<64;5;3M"
    );
    let shifted = MouseInput {
        modifiers: Modifiers::SHIFT | Modifiers::ALT,
        ..mouse(MouseAction::Press, Some(MouseButton::Right), start)
    };
    assert_eq!(encode(&mut engine, shifted), b"\x1b[<14;5;3M");

    // Detaching restores the screen and stops tracking.
    engine.feed(b"\x1b[?1002l\x1b[?1000l\x1b[?1006l\x1b[?1049l");
    assert!(!engine.mouse_tracking().unwrap());
    assert_eq!(engine.wheel_target().unwrap(), WheelTarget::Viewport);
    assert_eq!(
        encode(&mut engine, mouse(MouseAction::Press, left, start)),
        b""
    );
}

#[test]
fn the_wheel_moves_cursor_keys_on_an_untracked_alternate_screen() {
    let mut engine = engine(20, 5);
    assert_eq!(engine.wheel_target().unwrap(), WheelTarget::Viewport);
    // A pager on the alternate screen; alternate scroll is on by default.
    engine.feed(b"\x1b[?1049h");
    assert_eq!(
        engine.wheel_target().unwrap(),
        WheelTarget::CursorKeys { application: false }
    );
    engine.feed(b"\x1b[?1h");
    assert_eq!(
        engine.wheel_target().unwrap(),
        WheelTarget::CursorKeys { application: true }
    );
    engine.feed(b"\x1b[?1007l");
    assert_eq!(engine.wheel_target().unwrap(), WheelTarget::Viewport);
}

#[test]
fn agent_tui_keys_use_the_kitty_protocol_until_it_pops_its_flags() {
    let mut engine = engine(40, 6);
    engine.feed(AGENT_TUI);
    let shift_enter = key(Key::Enter, Modifiers::SHIFT, None, None);
    let control_c = key(Key::C, Modifiers::CONTROL, None, Some('c'));
    let text = key(Key::A, Modifiers::empty(), Some("a"), Some('a'));
    let shifted_text = KeyInput {
        consumed_modifiers: Modifiers::SHIFT,
        ..key(Key::A, Modifiers::SHIFT, Some("A"), Some('a'))
    };
    let escape = KeyInput::press(Key::Escape);
    let composing = KeyInput {
        composing: true,
        ..key(Key::E, Modifiers::empty(), Some("e"), Some('e'))
    };

    assert_eq!(engine.encode_key(&shift_enter).unwrap(), b"\x1b[13;2u");
    assert_eq!(engine.encode_key(&control_c).unwrap(), b"\x1b[99;5u");
    assert_eq!(engine.encode_key(&text).unwrap(), b"a");
    assert_eq!(engine.encode_key(&shifted_text).unwrap(), b"A");
    assert_eq!(engine.encode_key(&escape).unwrap(), b"\x1b[27u");
    assert_eq!(engine.encode_key(&composing).unwrap(), b"");
    assert_eq!(
        engine.encode_paste("first line\nsecond line").unwrap(),
        b"\x1b[200~first line\nsecond line\x1b[201~"
    );
    assert_eq!(engine.encode_focus(FocusChange::Gained).unwrap(), b"\x1b[I");

    engine.feed(b"\x1b[<u\x1b[?2004l\x1b[?1004l");
    // Ghostty's legacy encoding keeps Shift+Enter distinct in xterm's modifyOtherKeys form.
    assert_eq!(engine.encode_key(&shift_enter).unwrap(), b"\x1b[27;2;13~");
    assert_eq!(engine.encode_key(&control_c).unwrap(), b"\x03");
    assert_eq!(engine.encode_key(&escape).unwrap(), b"\x1b");
    let release = KeyInput {
        action: KeyAction::Release,
        ..text
    };
    assert_eq!(engine.encode_key(&release).unwrap(), b"");
    assert_eq!(engine.encode_paste("ls\n").unwrap(), b"ls\r");
    assert_eq!(engine.encode_focus(FocusChange::Lost).unwrap(), b"");
}

#[test]
fn pointer_positions_map_to_cells_clamped_into_the_grid() {
    let engine = engine(10, 4);
    let at = |x: f32, y: f32| engine.viewport_position(SurfacePoint { x, y });
    assert_eq!((at(0.0, 0.0).column, at(0.0, 0.0).row), (0, 0));
    let inside = at(4.0 + 25.0, 4.0 + 45.0);
    assert_eq!((inside.column, inside.row), (2, 2));
    let beyond = at(5000.0, -30.0);
    assert_eq!((beyond.column, beyond.row), (9, 0));
}

#[test]
fn clicks_select_cells_words_and_lines_and_drags_extend_them() {
    let mut engine = engine(20, 4);
    engine.feed(b"alpha beta gamma\r\nsecond row here");
    let now = Instant::now();

    // A single click selects nothing; a drag past a cell's threshold selects through it.
    assert_eq!(
        engine
            .press_selection(&press(point(1, 0, 0.2), now))
            .unwrap(),
        1
    );
    assert_eq!(
        engine
            .drag_selection(&drag(point(3, 0, 0.7), SelectionShape::Linear))
            .unwrap(),
        Some(SelectionAutoscroll::None)
    );
    assert_eq!(selected_columns(&mut engine)[0], Some((1, 3)));
    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("lph"));
    // Dragging back inside the pressed cell clears the selection.
    engine
        .drag_selection(&drag(point(1, 0, 0.3), SelectionShape::Linear))
        .unwrap();
    assert!(!engine.has_selection().unwrap());
    engine.release_selection(Some(point(1, 0, 0.3))).unwrap();

    // A second press in time selects the word, a third the line.
    let word = point(7, 0, 0.5);
    let later = now + Duration::from_secs(2);
    assert_eq!(engine.press_selection(&press(word, later)).unwrap(), 1);
    engine.release_selection(Some(word)).unwrap();
    let double = later + Duration::from_millis(100);
    assert_eq!(engine.press_selection(&press(word, double)).unwrap(), 2);
    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("beta"));
    // A word drag grows by whole words.
    engine
        .drag_selection(&drag(point(12, 0, 0.1), SelectionShape::Linear))
        .unwrap();
    assert_eq!(
        engine.selection_text().unwrap().as_deref(),
        Some("beta gamma")
    );
    engine.release_selection(Some(point(12, 0, 0.1))).unwrap();
    let triple = double + Duration::from_millis(100);
    assert_eq!(engine.press_selection(&press(word, triple)).unwrap(), 3);
    assert_eq!(
        engine.selection_text().unwrap().as_deref(),
        Some("alpha beta gamma")
    );

    // A press after the repeat interval starts over and clears the selection.
    let fresh = triple + REPEAT_INTERVAL * 2;
    assert_eq!(engine.press_selection(&press(word, fresh)).unwrap(), 1);
    assert!(!engine.has_selection().unwrap());
}

#[test]
fn rectangle_drags_select_columns_and_edge_drags_autoscroll() {
    let mut engine = engine(20, 4);
    engine.feed(b"0123456789\r\nabcdefghij\r\nklmnopqrst");
    let now = Instant::now();

    engine
        .press_selection(&press(point(2, 0, 0.1), now))
        .unwrap();
    engine
        .drag_selection(&drag(point(4, 2, 0.9), SelectionShape::Rectangle))
        .unwrap();
    assert_eq!(
        selected_columns(&mut engine)[..3],
        [Some((2, 4)), Some((2, 4)), Some((2, 4))]
    );
    assert_eq!(
        engine.selection_text().unwrap().as_deref(),
        Some("234\ncde\nmno")
    );

    let above = SurfacePoint { x: 30.0, y: 0.0 };
    assert_eq!(
        engine
            .drag_selection(&drag(above, SelectionShape::Linear))
            .unwrap(),
        Some(SelectionAutoscroll::Up)
    );
    engine.release_selection(None).unwrap();
    assert_eq!(
        engine
            .autoscroll_selection(&drag(above, SelectionShape::Linear))
            .unwrap(),
        None
    );

    // Without a press in progress, drags change nothing.
    engine.cancel_selection_gesture();
    assert_eq!(engine.selection_click_count().unwrap(), 0);
    assert_eq!(
        engine
            .drag_selection(&drag(point(5, 1, 0.5), SelectionShape::Linear))
            .unwrap(),
        None
    );
    assert!(engine.has_selection().unwrap());
}
