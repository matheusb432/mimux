use std::{io::Read, sync::Arc};

use mimux_models::{
    ProjectPath, SessionName,
    files::AbsolutePath,
    terminal::{
        AttachedTerminal, TerminalCell, TerminalView, TerminalVisibility,
        dimensions::TerminalDimensions,
    },
};
use thiserror::Error;

/// A validated terminal destination prepared by the application layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalTarget {
    MultiplexerSession {
        session_name: SessionName,
    },
    ProjectShell {
        session_name: SessionName,
        directory: ProjectPath,
    },
}

impl TerminalTarget {
    #[must_use]
    pub const fn session_name(&self) -> &SessionName {
        match self {
            Self::MultiplexerSession { session_name } | Self::ProjectShell { session_name, .. } => {
                session_name
            }
        }
    }
}

/// Bounded terminal input; a full queue backpressures the sender until the terminal reads.
pub type TerminalInput = tokio::sync::mpsc::Sender<Vec<u8>>;

/// The owned byte streams transferred from one terminal session to its bridge.
pub struct TerminalIo {
    reader: Box<dyn Read + Send>,
    input: TerminalInput,
}

/// Resolves the live working directory represented by one terminal attachment.
pub trait TerminalWorkingDirectory: Send + Sync {
    fn current_directory(&self) -> Result<AbsolutePath, TerminalWorkingDirectoryError>;
}

struct UnavailableTerminalWorkingDirectory;

impl TerminalWorkingDirectory for UnavailableTerminalWorkingDirectory {
    fn current_directory(&self) -> Result<AbsolutePath, TerminalWorkingDirectoryError> {
        Err(TerminalWorkingDirectoryError::Unavailable)
    }
}

/// Applies a viewer's view to one terminal attachment.
pub trait TerminalVisibilityControl: Send + Sync {
    /// Lets a hidden attachment stop sizing windows it shares with other clients. An attachment
    /// that [repaints withheld output](Self::repaints_withheld_output) also stops its output for
    /// a withheld view and repaints its screen when the view changes again.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal adapter cannot apply the change.
    fn set_view(&self, view: TerminalView) -> anyhow::Result<()>;

    /// Whether a withheld view stops the attachment's output until a later view repaints its
    /// screen, so the stream may drop output it reads in between.
    fn repaints_withheld_output(&self) -> bool {
        false
    }

    /// Repaints the attachment's whole screen, as after a withheld view that failed to apply,
    /// whose output the stream dropped meanwhile.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal adapter cannot repaint.
    fn repaint(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Shows one of a session's terminals in place of the one an attachment shows.
pub trait TerminalCompanionControl: Send + Sync {
    /// Shows `attached`, unless it already shows or does not run; it may block until the
    /// attachment shows it.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot reach the attachment.
    fn show(&self, attached: AttachedTerminal) -> anyhow::Result<()>;
}

/// Controls an attachment that shares no windows with other clients.
struct UnsharedTerminalVisibility;

impl TerminalVisibilityControl for UnsharedTerminalVisibility {
    fn set_view(&self, _view: TerminalView) -> anyhow::Result<()> {
        Ok(())
    }
}

impl TerminalIo {
    #[must_use]
    pub fn new(reader: Box<dyn Read + Send>, input: TerminalInput) -> Self {
        Self { reader, input }
    }

    #[must_use]
    pub fn into_parts(self) -> (Box<dyn Read + Send>, TerminalInput) {
        (self.reader, self.input)
    }
}

/// One live terminal child consumed by the server stream bridge.
///
/// Input senders must be dropped before `shutdown`. Shutdown is bounded and always reaps the
/// child.
pub trait TerminalSession: Send {
    fn take_io(&mut self) -> Option<TerminalIo>;
    fn working_directory(&self) -> Arc<dyn TerminalWorkingDirectory> {
        Arc::new(UnavailableTerminalWorkingDirectory)
    }
    fn visibility_control(&self) -> Arc<dyn TerminalVisibilityControl> {
        Arc::new(UnsharedTerminalVisibility)
    }
    /// Follows the terminal the attachment shows, for attachments that show their session's
    /// companions; other attachments show their session's own terminal throughout.
    fn attached_terminal(&self) -> Option<tokio::sync::watch::Receiver<AttachedTerminal>> {
        None
    }
    /// Shows the terminals a client names, for attachments that show their session's companions.
    fn companion_control(&self) -> Option<Arc<dyn TerminalCompanionControl>> {
        None
    }
    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()>;
    fn shutdown(self: Box<Self>);
}

#[derive(Debug, Error)]
pub enum TerminalWorkingDirectoryError {
    #[error("terminal working directory is unavailable")]
    Unavailable,
    #[error("failed to inspect terminal working directory")]
    Inspection(#[source] anyhow::Error),
}

pub trait TerminalClient: Send + Sync + 'static {
    /// Returns the names of terminal sessions owned by this adapter.
    ///
    /// # Errors
    ///
    /// Returns an error when session discovery cannot complete reliably.
    fn session_names(&self) -> Result<Vec<SessionName>, TerminalClientError>;

    /// Reports whether the prepared terminal target is available.
    ///
    /// # Errors
    ///
    /// Returns an error when target inspection cannot complete reliably.
    fn target_exists(&self, target: &TerminalTarget) -> Result<bool, TerminalClientError>;

    /// Opens a terminal for the prepared target.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal process cannot start.
    fn open(
        &self,
        target: &TerminalTarget,
        dimensions: TerminalDimensions,
        visibility: TerminalVisibility,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError>;

    /// Creates a detached project terminal session whose shell starts in `directory`.
    ///
    /// # Errors
    ///
    /// Returns an error when the adapter cannot create the session, including
    /// [`TerminalClientError::AlreadyExists`] when it refuses to reuse a live session.
    fn create(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), TerminalClientError>;

    /// Terminates a named session, returning false when it is absent.
    ///
    /// # Errors
    /// Returns an error when process termination fails.
    fn delete(&self, session_name: &SessionName) -> Result<bool, TerminalClientError>;

    /// Finds the working directory of the named session's pane under `cell`, or none when the
    /// adapter cannot place the cell in a pane.
    ///
    /// # Errors
    ///
    /// Returns an error when the session cannot be inspected.
    fn cell_working_directory(
        &self,
        _session_name: &SessionName,
        _cell: TerminalCell,
    ) -> Result<Option<AbsolutePath>, TerminalClientError> {
        Ok(None)
    }
}

impl<T: TerminalClient + ?Sized> TerminalClient for Arc<T> {
    fn delete(&self, session_name: &SessionName) -> Result<bool, TerminalClientError> {
        (**self).delete(session_name)
    }

    fn session_names(&self) -> Result<Vec<SessionName>, TerminalClientError> {
        (**self).session_names()
    }

    fn target_exists(&self, target: &TerminalTarget) -> Result<bool, TerminalClientError> {
        (**self).target_exists(target)
    }

    fn open(
        &self,
        target: &TerminalTarget,
        dimensions: TerminalDimensions,
        visibility: TerminalVisibility,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        (**self).open(target, dimensions, visibility)
    }

    fn create(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), TerminalClientError> {
        (**self).create(session_name, directory)
    }

    fn cell_working_directory(
        &self,
        session_name: &SessionName,
        cell: TerminalCell,
    ) -> Result<Option<AbsolutePath>, TerminalClientError> {
        (**self).cell_working_directory(session_name, cell)
    }
}

#[derive(Debug, Error)]
pub enum TerminalClientError {
    #[error("failed to delete terminal session")]
    Deletion(#[source] anyhow::Error),
    #[error("failed to inspect terminal target")]
    Inspection(#[source] anyhow::Error),
    #[error("failed to open terminal target")]
    Open(#[source] anyhow::Error),
    /// The connection to the configured host that runs the terminal failed or went unanswered, as
    /// `failure` says; the error's root cause says why the host did not answer, and its contexts
    /// name the attempt.
    #[error("the terminal's host is not answering")]
    HostUnreachable {
        failure: mimux_models::RemoteHostFailureKind,
        #[source]
        error: anyhow::Error,
    },
    #[error("failed to create terminal target")]
    Creation(#[source] anyhow::Error),
    #[error("terminal session already exists: {session_name}")]
    AlreadyExists { session_name: SessionName },
    #[error("{adapter} terminal adapter does not support {target_kind} targets")]
    UnsupportedTarget {
        adapter: &'static str,
        target_kind: &'static str,
    },
}
