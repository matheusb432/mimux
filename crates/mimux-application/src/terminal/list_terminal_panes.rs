use mimux_models::terminal::TerminalSessionPanes;
use thiserror::Error;

use crate::ports::TerminalPaneClient;

#[derive(Debug)]
pub struct ListTerminalPanes;

#[derive(Debug, Error)]
pub enum ListTerminalPanesError {
    #[error("listing panes requires the tmux lifecycle")]
    UnsupportedLifecycle,
    #[error("listing terminal panes")]
    Panes(#[source] anyhow::Error),
}

/// Lists every pane of this machine's sessions through `panes`, this machine's tmux, which other
/// lifecycles lack.
#[cqrsy::query]
#[expect(
    clippy::ref_option,
    reason = "cqrsy admits only borrowed dependencies, and other lifecycles have no tmux"
)]
pub async fn execute(
    _query: ListTerminalPanes,
    panes: &Option<impl TerminalPaneClient>,
) -> Result<Vec<TerminalSessionPanes>, ListTerminalPanesError> {
    panes
        .as_ref()
        .ok_or(ListTerminalPanesError::UnsupportedLifecycle)?
        .list_panes()
        .await
        .map_err(ListTerminalPanesError::Panes)
}
