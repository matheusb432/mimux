//! Terminal value objects.

pub mod dimensions;
mod pasted_path;
mod path_token;
mod remote_host;
mod scratch_session;
mod session_name;
mod visibility;

pub use pasted_path::shell_escaped_path;
pub use path_token::{
    TerminalCell, TerminalPathKind, TerminalPathToken, TerminalRowCells, TerminalRowCellsError,
    is_path_token_delimiter,
};
pub use remote_host::{
    HostSession, RemoteHost, RemoteHostConnection, RemoteHostConnectionError, RemoteHostError,
    RemoteHostListing, RemoteHostSessions, RemoteHostTime,
};
pub use scratch_session::{ScratchSessionBase, ScratchSessionBaseError};
pub use session_name::{SessionName, SessionNameError};
pub use visibility::TerminalVisibility;

/// Returns the terminal control byte represented by a supported Ctrl character.
#[must_use]
pub const fn terminal_control_byte(character: char) -> Option<u8> {
    match character {
        ' ' | '@' | '2' => Some(0x00),
        'A'..='Z' => Some(character as u8 - b'A' + 1),
        'a'..='z' => Some(character as u8 - b'a' + 1),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}
