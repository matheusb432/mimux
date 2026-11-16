//! What a link click reads at a cell: its hyperlink (OSC 8) and its row's text.
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use std::num::{NonZeroU16, NonZeroU32};

use mimux_terminal_engine::{
    CellPixelSize, EngineOptions, GridSize, Padding, SurfaceLayout, TerminalEngine,
    ViewportPosition,
};

fn engine(columns: u16, rows: u16) -> TerminalEngine {
    TerminalEngine::new(EngineOptions {
        layout: SurfaceLayout {
            grid: GridSize::new(
                NonZeroU16::new(columns).unwrap(),
                NonZeroU16::new(rows).unwrap(),
            ),
            cell: CellPixelSize::new(NonZeroU32::new(10).unwrap(), NonZeroU32::new(20).unwrap()),
            padding: Padding::default(),
        },
        scrollback_bytes_max: 1_000_000,
    })
    .unwrap()
}

const fn at(column: u16, row: u16) -> ViewportPosition {
    ViewportPosition { column, row }
}

#[test]
fn a_hyperlinked_cell_names_its_destination_and_others_none() {
    let mut engine = engine(40, 3);
    engine.feed(b"see \x1b]8;;https://example.com/docs\x1b\\the docs\x1b]8;;\x1b\\ here");

    assert_eq!(
        engine.hyperlink_at(at(6, 0)).unwrap().as_deref(),
        Some("https://example.com/docs")
    );
    assert_eq!(engine.hyperlink_at(at(1, 0)).unwrap(), None);
    assert_eq!(engine.hyperlink_at(at(14, 0)).unwrap(), None);
    assert_eq!(engine.hyperlink_at(at(0, 2)).unwrap(), None);
}

#[test]
fn a_long_hyperlink_is_read_whole() {
    let mut engine = engine(20, 2);
    let destination = format!("https://example.com/{}", "a".repeat(1500));
    engine.feed(format!("\x1b]8;;{destination}\x1b\\link\x1b]8;;\x1b\\").as_bytes());

    assert_eq!(engine.hyperlink_at(at(0, 0)).unwrap(), Some(destination));
}

#[test]
fn a_row_reads_as_its_text_with_leading_blanks_and_without_trailing_ones() {
    let mut engine = engine(30, 3);
    engine.feed("first line\r\n   src/main.rs:12 \u{4e16}\u{754c} end   ".as_bytes());

    assert_eq!(engine.viewport_row_text(0).unwrap(), "first line");
    assert_eq!(
        engine.viewport_row_text(1).unwrap(),
        "   src/main.rs:12 \u{4e16}\u{754c} end"
    );
    assert_eq!(engine.viewport_row_text(2).unwrap(), "");
    assert!(engine.viewport_row_text(3).is_err());
}
