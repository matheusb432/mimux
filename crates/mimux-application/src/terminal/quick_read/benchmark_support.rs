//! Deterministic terminal byte fixtures shared by quick-read tests and benchmarks.

/// A path printed directly in the main pane, without cursor-addressed redraws.
pub const MAIN_PANE_PATH: &[u8] =
    b"/home/developer/projects/mimux/crates/mimux-application/src/terminal/quick_read/detector.rs\r\n";

/// The semantic path represented by [`MAIN_PANE_PATH`] and [`TMUX_POPUP_WRAPPED_PATH`].
pub const EXPECTED_PATH: &str =
    "/home/developer/projects/mimux/crates/mimux-application/src/terminal/quick_read/detector.rs";

/// Cursor-addressed path bytes captured from an attached tmux 3.4 popup.
///
/// The capture used an `xterm-256color` client at 42 columns by 12 rows and a 36-column by
/// 8-row popup. This slice starts when tmux positions the cursor for the first path fragment and
/// ends at the first non-positioning control after the path. The full capture was 1,699 bytes;
/// popup borders, status text, and attach/detach setup are intentionally outside this fixture.
pub const TMUX_POPUP_WRAPPED_PATH: &[u8] = b"\
\x1b[3;4H/home/developer/projects/mimux/crates/mi\
\x1b[4;4Hmux-application/src/terminal/quick\
\x1b[5;4H_read/detector.rs\
\x1b[6;4H\x1b[?25l";
