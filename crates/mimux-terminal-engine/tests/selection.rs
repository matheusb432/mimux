//! How output fed in batches keeps or drops the selection, over invented VT fixtures.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use std::num::{NonZeroU16, NonZeroU32};

use mimux_terminal_engine::{
    CellPixelSize, EngineOptions, GridSize, Padding, SurfaceLayout, TerminalEngine, TerminalEvent,
    ViewportPosition,
};

/// A 12x3 terminal whose top row holds the selected word `gamma`, with `alpha beta` above it in
/// history.
fn engine_with_gamma_selected() -> TerminalEngine {
    let mut engine = TerminalEngine::new(EngineOptions {
        layout: SurfaceLayout {
            grid: GridSize::new(NonZeroU16::new(12).unwrap(), NonZeroU16::new(3).unwrap()),
            cell: CellPixelSize::new(NonZeroU32::new(10).unwrap(), NonZeroU32::new(20).unwrap()),
            padding: Padding::default(),
        },
        scrollback_bytes_max: 1_000_000,
    })
    .unwrap();
    engine.feed(b"alpha beta\r\ngamma\r\ndelta\r\n$ ");
    assert!(
        engine
            .select_word(ViewportPosition { column: 1, row: 0 })
            .unwrap()
    );
    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("gamma"));
    engine
}

#[test]
fn a_batch_that_scrolls_the_selected_text_into_history_keeps_the_selection() {
    let mut engine = engine_with_gamma_selected();

    let mut batch = engine.output_batch();
    batch.feed(b"\r\nepsilon");
    batch.feed(b"\r\nzeta");
    batch.feed(b"\r\n$ ");
    drop(batch);

    assert_eq!(engine.selection_text().unwrap().as_deref(), Some("gamma"));
}

#[test]
fn a_batch_whose_last_chunk_clears_the_screen_drops_the_selection() {
    let mut engine = engine_with_gamma_selected();

    let mut batch = engine.output_batch();
    batch.feed(b"\r\nepsilon\r\n$ ");
    // What `clear` writes: home, erase the screen, then erase the scrollback.
    batch.feed(b"\x1b[H\x1b[2J\x1b[3J$ ");
    drop(batch);

    assert!(!engine.has_selection().unwrap());
}

#[test]
fn a_batch_whose_middle_chunk_overwrites_the_selected_cells_drops_the_selection() {
    let mut engine = engine_with_gamma_selected();

    let mut batch = engine.output_batch();
    batch.feed(b"ls");
    batch.feed(b"\x1b7\x1b[1;1Hkappa\x1b8");
    batch.feed(b"\r\n");
    drop(batch);

    assert!(!engine.has_selection().unwrap());
}

#[test]
fn a_batch_returns_each_chunks_events_as_it_parses_the_chunk() {
    let mut engine = engine_with_gamma_selected();

    let mut batch = engine.output_batch();
    let first = batch.feed(b"\x1b[6n");
    let second = batch.feed(b"ls\x1b[6n");

    assert_eq!(first, [TerminalEvent::Reply(b"\x1b[3;3R".to_vec())]);
    assert_eq!(second, [TerminalEvent::Reply(b"\x1b[3;5R".to_vec())]);
}
