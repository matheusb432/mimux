use mimux_models::{
    SessionName,
    terminal::{TerminalCaptureLineCount, TerminalPaneLookupError, find_session_pane},
    terminal_activity::TerminalPaneId,
};
use thiserror::Error;

use crate::ports::TerminalPaneClient;

/// Bounds the text one capture returns; longer text keeps its last lines.
pub const TERMINAL_CAPTURE_BYTES_MAX: usize = 256 * 1024;

#[derive(Debug)]
pub struct CaptureTerminalSession {
    pub session_name: SessionName,
    /// The session's pane to read; absent for the pane the session shows.
    pub pane: Option<TerminalPaneId>,
    /// The lines to read from the end of the pane's history and screen; absent for its screen.
    pub line_count: Option<TerminalCaptureLineCount>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct CaptureTerminalSessionOk {
    pub pane: TerminalPaneId,
    /// One line per row with wrapped rows joined, each ending in a newline, without trailing
    /// whitespace or blank lines at the end.
    pub text: String,
    /// Whether [`TERMINAL_CAPTURE_BYTES_MAX`] dropped earlier text.
    pub truncated: bool,
}

#[derive(Debug, Error)]
pub enum CaptureTerminalSessionError {
    #[error("reading panes requires a multiplexer lifecycle")]
    UnsupportedLifecycle,
    #[error(transparent)]
    NotFound(#[from] TerminalPaneLookupError),
    #[error("reading the terminal pane")]
    Panes(#[source] anyhow::Error),
}

/// Reads the text a session's pane shows through `panes`, this machine's multiplexer, as plain
/// text: its screen, or its last lines of history and screen.
#[cqrsy::query]
#[expect(
    clippy::ref_option,
    reason = "cqrsy admits only borrowed dependencies, and the direct-shell lifecycle has no panes"
)]
pub async fn execute(
    query: CaptureTerminalSession,
    panes: &Option<impl TerminalPaneClient>,
) -> Result<CaptureTerminalSessionOk, CaptureTerminalSessionError> {
    let CaptureTerminalSession {
        session_name,
        pane,
        line_count,
    } = query;
    let panes = panes
        .as_ref()
        .ok_or(CaptureTerminalSessionError::UnsupportedLifecycle)?;
    let sessions = panes
        .list_panes()
        .await
        .map_err(CaptureTerminalSessionError::Panes)?;
    let pane = find_session_pane(&sessions, &session_name, pane)?.id;
    let captured = panes
        .capture_pane(pane, line_count)
        .await
        .map_err(CaptureTerminalSessionError::Panes)?;
    let (text, truncated) = bounded_text(&captured, line_count);
    Ok(CaptureTerminalSessionOk {
        pane,
        text,
        truncated,
    })
}

/// Trims `captured`'s line ends and trailing blank lines, keeps its last `line_count` lines, and
/// then the last of those that fit [`TERMINAL_CAPTURE_BYTES_MAX`], cutting a lone longer line to
/// its end. Returns the text and whether the byte bound dropped any.
fn bounded_text(captured: &str, line_count: Option<TerminalCaptureLineCount>) -> (String, bool) {
    let mut lines = captured.lines().map(str::trim_end).collect::<Vec<_>>();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    if let Some(count) = line_count {
        lines.drain(..lines.len().saturating_sub(count.get().into()));
    }
    let mut bytes = 0;
    let mut kept = 0;
    for line in lines.iter().rev() {
        let line_bytes = line.len() + 1;
        if bytes + line_bytes > TERMINAL_CAPTURE_BYTES_MAX {
            break;
        }
        bytes += line_bytes;
        kept += 1;
    }
    let truncated = kept < lines.len();
    let mut text = String::with_capacity(bytes);
    if kept == 0
        && let Some(last) = lines.last()
    {
        let mut start = last.len() - (TERMINAL_CAPTURE_BYTES_MAX - 1);
        while !last.is_char_boundary(start) {
            start += 1;
        }
        text.push_str(&last[start..]);
        text.push('\n');
        return (text, truncated);
    }
    for line in &lines[lines.len() - kept..] {
        text.push_str(line);
        text.push('\n');
    }
    (text, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(count: u32) -> TerminalCaptureLineCount {
        TerminalCaptureLineCount::try_new(count).unwrap()
    }

    #[test]
    fn captures_drop_trailing_whitespace_and_blank_lines() {
        assert_eq!(
            bounded_text("$ ls  \nsrc\tdocs\t\n$ \n\n   \n", None),
            ("$ ls\nsrc\tdocs\n$\n".to_owned(), false)
        );
        assert_eq!(bounded_text("\n\n", None), (String::new(), false));
    }

    #[test]
    fn a_line_count_keeps_the_last_lines_with_text() {
        let captured = "one\ntwo\nthree\nfour\n\n\n";
        assert_eq!(
            bounded_text(captured, Some(lines(2))),
            ("three\nfour\n".to_owned(), false)
        );
        assert_eq!(
            bounded_text(captured, Some(lines(10))),
            ("one\ntwo\nthree\nfour\n".to_owned(), false)
        );
    }

    #[test]
    fn the_byte_bound_keeps_the_last_lines_that_fit() {
        let line = "x".repeat(1023);
        let captured = format!("first\n{}", format!("{line}\n").repeat(256));
        let (text, truncated) = bounded_text(&captured, None);
        assert!(truncated);
        assert_eq!(text.len(), TERMINAL_CAPTURE_BYTES_MAX);
        assert!(!text.contains("first"));

        let wide = format!("{}é", "a".repeat(TERMINAL_CAPTURE_BYTES_MAX));
        let (text, truncated) = bounded_text(&wide, None);
        assert!(truncated);
        assert!(text.len() <= TERMINAL_CAPTURE_BYTES_MAX);
        assert!(text.ends_with("é\n"));
    }
}
