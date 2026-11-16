use mimux_models::terminal::TerminalSessionPanes;
use thiserror::Error;

use crate::ports::TerminalPaneClient;

#[derive(Debug)]
pub struct ListTerminalPanes;

#[derive(Debug, Error)]
pub enum ListTerminalPanesError {
    #[error("listing panes requires a multiplexer lifecycle")]
    UnsupportedLifecycle,
    #[error("listing terminal panes")]
    Panes(#[source] anyhow::Error),
}

/// Lists every pane of this machine's sessions through `panes`, this machine's multiplexer,
/// which the direct-shell lifecycle lacks.
#[cqrsy::query]
#[expect(
    clippy::ref_option,
    reason = "cqrsy admits only borrowed dependencies, and the direct-shell lifecycle has no panes"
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
