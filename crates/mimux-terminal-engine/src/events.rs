use libghostty_vt::terminal::{self, ClipboardLocation, ClipboardWriteError};

/// Something the program in the terminal asked the application to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalEvent {
    Bell,
    /// The title set through OSC 0 or 2; empty when the program cleared it.
    TitleChanged(String),
    /// The working directory reported through OSC 7, 9, or 1337.
    WorkingDirectoryChanged(String),
    ClipboardWrite(ClipboardWrite),
    /// Bytes answering a query such as a device status or attributes request; write them to
    /// the session's input.
    Reply(Vec<u8>),
}

/// A program's request to replace a clipboard's contents (OSC 52, OSC 1337 Copy, or a Kitty
/// clipboard protocol write, OSC 5522).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardWrite {
    pub destination: ClipboardDestination,
    /// Plain text to store; `None` asks to clear the clipboard.
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClipboardDestination {
    Standard,
    Primary,
    Selection,
}

impl ClipboardWrite {
    pub(crate) fn from_upstream(
        write: &terminal::ClipboardWrite<'_>,
    ) -> Result<Self, ClipboardWriteError> {
        let destination = match write.location() {
            ClipboardLocation::Standard => ClipboardDestination::Standard,
            ClipboardLocation::Primary => ClipboardDestination::Primary,
            ClipboardLocation::Selection => ClipboardDestination::Selection,
        };
        let mut contents = write.contents().peekable();
        if contents.peek().is_none() {
            return Ok(Self {
                destination,
                text: None,
            });
        }
        let text = contents
            .find(|content| content.mime.starts_with("text/plain"))
            .ok_or(ClipboardWriteError::Unsupported)?
            .data;
        let text = std::str::from_utf8(text).map_err(|_| ClipboardWriteError::InvalidData)?;
        Ok(Self {
            destination,
            text: Some(text.to_owned()),
        })
    }
}
