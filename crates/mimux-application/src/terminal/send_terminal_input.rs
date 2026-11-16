use mimux_models::{
    SessionName,
    terminal::{TerminalPaneInput, TerminalPaneLookupError, find_session_pane},
    terminal_activity::TerminalPaneId,
};
use thiserror::Error;

use crate::ports::TerminalPaneClient;

#[derive(Debug)]
pub struct SendTerminalInput {
    pub session_name: SessionName,
    /// The session's pane to type into; absent for the pane the session shows.
    pub pane: Option<TerminalPaneId>,
    pub input: TerminalPaneInput,
}

#[derive(Debug, Error)]
pub enum SendTerminalInputError {
    #[error("typing into panes requires a multiplexer lifecycle")]
    UnsupportedLifecycle,
    #[error(transparent)]
    NotFound(#[from] TerminalPaneLookupError),
    #[error("typing into the terminal pane")]
    Panes(#[source] anyhow::Error),
}

/// Types into a session's pane through `panes`, this machine's multiplexer, whatever the pane runs,
/// and returns the pane it typed into.
#[cqrsy::command]
#[expect(
    clippy::ref_option,
    reason = "cqrsy admits only borrowed dependencies, and the direct-shell lifecycle has no panes"
)]
pub async fn execute(
    command: SendTerminalInput,
    panes: &Option<impl TerminalPaneClient>,
) -> Result<TerminalPaneId, SendTerminalInputError> {
    let SendTerminalInput {
        session_name,
        pane,
        input,
    } = command;
    let panes = panes
        .as_ref()
        .ok_or(SendTerminalInputError::UnsupportedLifecycle)?;
    let sessions = panes
        .list_panes()
        .await
        .map_err(SendTerminalInputError::Panes)?;
    let pane = find_session_pane(&sessions, &session_name, pane)?.id;
    panes
        .send_input(pane, &input)
        .await
        .map_err(SendTerminalInputError::Panes)?;
    Ok(pane)
}
