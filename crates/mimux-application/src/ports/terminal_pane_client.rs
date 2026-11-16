use mimux_models::{
    terminal::{TerminalCaptureLineCount, TerminalPaneInput, TerminalSessionPanes},
    terminal_activity::TerminalPaneId,
};

/// The panes of this machine's multiplexer sessions, which callers list, read, and type into.
pub trait TerminalPaneClient: Send + Sync + 'static {
    /// Lists every session with its panes, in the multiplexer's order; a machine without a running
    /// multiplexer server has none.
    fn list_panes(&self) -> impl Future<Output = anyhow::Result<Vec<TerminalSessionPanes>>> + Send;

    /// Reads the text `pane` shows as plain text with wrapped lines joined, starting
    /// `history_lines` lines up its history, or at its screen's top without them.
    fn capture_pane(
        &self,
        pane: TerminalPaneId,
        history_lines: Option<TerminalCaptureLineCount>,
    ) -> impl Future<Output = anyhow::Result<String>> + Send;

    /// Types `input` into `pane`: its text, then each key, then Enter when it submits.
    fn send_input(
        &self,
        pane: TerminalPaneId,
        input: &TerminalPaneInput,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}
