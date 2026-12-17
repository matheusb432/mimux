//! Terminal value objects.

mod attached_terminal;
pub mod dimensions;
mod instance_port;
mod key_frame;
mod link_click;
mod output_cadence;
mod pane;
mod pane_input;
mod pasted_path;
mod path_token;
mod quit_key;
mod remote_host;
mod scratch_session;
mod scratch_toggle_key;
mod session_companion;
mod session_name;
mod shell_word;
mod tool_launch;
mod visibility;

pub use attached_terminal::AttachedTerminal;
pub use instance_port::TerminalInstancePort;
pub use link_click::{
    LinkClick, LinkClickOrigin, LinkTarget, OpenLinkCommand, OpenLinkCommandError,
};
pub use output_cadence::{TerminalOutputCadence, TerminalOutputCadenceError};
pub use pane::{
    TERMINAL_CAPTURE_LINES_MAX, TerminalCaptureLineCount, TerminalCaptureLineCountError,
    TerminalPane, TerminalPaneForegroundGroup, TerminalPaneLookupError, TerminalSessionPanes,
    find_session_pane,
};
pub use pane_input::{
    TERMINAL_COMMAND_LINE_BYTES_MAX, TERMINAL_INPUT_KEYS_MAX, TERMINAL_INPUT_TEXT_BYTES_MAX,
    TerminalCommandLine, TerminalCommandLineError, TerminalControlLetter, TerminalInputKey,
    TerminalInputKeyError, TerminalInputText, TerminalInputTextError, TerminalPaneInput,
    TerminalPaneInputError,
};
pub use pasted_path::shell_escaped_path;
pub use path_token::{
    TerminalCell, TerminalPathKind, TerminalPathToken, TerminalRowCells, TerminalRowCellsError,
    is_path_token_delimiter,
};
pub use quit_key::{QuitKeyInput, QuitKeyPress, foreground_agent_from_process_names};
pub use remote_host::{
    GatewayMachine, HostSession, LocalNetwork, MachineName, NetworkInterfaceName,
    NetworkInterfaceNameError, REMOTE_HOST_WAKE_CHECK_INTERVAL, REMOTE_HOST_WAKE_DURATION_USUAL,
    REMOTE_HOST_WAKE_WAIT_MAX, RemoteHost, RemoteHostConnection, RemoteHostConnectionError,
    RemoteHostError, RemoteHostFailureKind, RemoteHostLanProbe, RemoteHostListing,
    RemoteHostPowerChange, RemoteHostPowerChangeKind, RemoteHostPowerDown, RemoteHostSessions,
    RemoteHostShutdownKind, RemoteHostSignOfLife, RemoteHostSignals, RemoteHostSleepReason,
    RemoteHostSleepRecord, RemoteHostSleepRecordError, RemoteHostTailnet, RemoteHostTailnetPeer,
    RemoteHostTailnetPing, RemoteHostTime, RemoteHostUnavailable, RemoteHostUnavailableCause,
    RemoteHostWake, RemoteHostWakeProgress, RemoteHostWakeRefusal, RemoteHostWakeTarget,
    RemoteHostWakeTargets, RemoteHostWakeTargetsError, remote_host_waker,
};
pub use scratch_session::{ScratchSessionBase, ScratchSessionBaseError};
pub use scratch_toggle_key::ScratchToggleInput;
pub use session_companion::{SessionCompanion, is_companion};
pub use session_name::{SessionName, SessionNameError};
pub use shell_word::{shell_word, shell_words};
pub use tool_launch::TerminalToolLaunch;
pub use visibility::{TerminalView, TerminalViewer, TerminalVisibility};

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
