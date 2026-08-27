use mimux_models::SessionName;
use thiserror::Error;

use crate::ports::{TerminalClient, TerminalClientError};

#[derive(Debug)]
pub struct CheckTerminalSession {
    pub session_name: SessionName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckTerminalSessionOk {
    Live,
    Missing,
}

#[derive(Debug, Error)]
pub enum CheckTerminalSessionError {
    #[error("inspecting multiplexer session")]
    Inspection(#[from] TerminalClientError),
}

pub fn execute(
    query: CheckTerminalSession,
    terminal: &dyn TerminalClient,
) -> Result<CheckTerminalSessionOk, CheckTerminalSessionError> {
    let CheckTerminalSession { session_name } = query;
    let live = terminal.session_exists(&session_name)?;
    Ok(if live {
        CheckTerminalSessionOk::Live
    } else {
        CheckTerminalSessionOk::Missing
    })
}
