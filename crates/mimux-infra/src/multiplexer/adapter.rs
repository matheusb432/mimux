//! Implements the terminal ports once for every multiplexer driver.

use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
};

use mimux_application::ports::{
    TerminalClient, TerminalClientError, TerminalIo, TerminalSession, TerminalTarget,
    TerminalVisibilityControl, TerminalWorkingDirectory, TerminalWorkingDirectoryError,
};
use mimux_models::{
    ProjectPath, SessionName, SessionNameError,
    files::AbsolutePath,
    terminal::{TerminalCell, TerminalVisibility, dimensions::TerminalDimensions},
};

use super::{
    Multiplexer, MultiplexerError, driver::MultiplexerDriver, output_failure, run_bounded,
    run_interactive, server_start::MultiplexerServerStart, validated_session_names,
};
use crate::{
    child_process_log::{ChildProcessVerbosity, run_logged_status},
    pty::{ChildSpec, PtyProcess},
};

/// Attaches, inspects, creates, and deletes the sessions of one multiplexer.
///
/// # Examples
///
/// ```
/// use mimux_infra::{
///     multiplexer::{Multiplexer as _, MultiplexerAdapter},
///     tmux::Tmux,
/// };
///
/// let adapter = MultiplexerAdapter::new(Tmux::default(), "/home/user".into());
/// assert_eq!(adapter.label(), "tmux");
/// ```
#[derive(Clone, Debug)]
pub struct MultiplexerAdapter<D> {
    driver: D,
    /// Neutral working directory for attach clients.
    home: PathBuf,
    server_start: MultiplexerServerStart,
}

impl<D> MultiplexerAdapter<D> {
    #[must_use]
    pub fn new(driver: D, home: PathBuf) -> Self {
        Self {
            driver,
            home,
            server_start: MultiplexerServerStart::production(),
        }
    }

    /// Starts servers as direct children so tests do not need a systemd user manager.
    #[cfg(test)]
    pub(crate) fn direct(driver: D) -> Self {
        Self {
            driver,
            home: PathBuf::from("/"),
            server_start: MultiplexerServerStart::direct(),
        }
    }
}

fn list_session_names<D: MultiplexerDriver>(driver: &D) -> Result<Vec<SessionName>, String> {
    let mut names = validated_session_names(driver.list_session_names()?);
    names.retain(D::addresses);
    Ok(names)
}

fn has_session<D: MultiplexerDriver>(driver: &D, name: &SessionName) -> Result<bool, String> {
    if !D::addresses(name) {
        return Ok(false);
    }
    driver.session_exists(name)
}

fn create_detached_session<D: MultiplexerDriver>(
    driver: &D,
    server_start: MultiplexerServerStart,
    name: &SessionName,
    directory: &ProjectPath,
) -> Result<(), TerminalClientError> {
    if !D::addresses(name) {
        return Err(TerminalClientError::Creation(anyhow::anyhow!(
            "{} cannot address a session named {name}",
            D::LABEL
        )));
    }
    if has_session(driver, name)
        .map_err(anyhow::Error::msg)
        .map_err(TerminalClientError::Inspection)?
    {
        return Err(TerminalClientError::AlreadyExists {
            session_name: name.clone(),
        });
    }
    let output = run_bounded(
        D::LABEL,
        &mut driver.create_session_command(server_start, name, directory),
        ChildProcessVerbosity::Info,
    )
    .map_err(anyhow::Error::msg)
    .map_err(TerminalClientError::Creation)?;
    if output.status.success() {
        return Ok(());
    }
    // A concurrent creator may have taken the name after the first check.
    if has_session(driver, name).unwrap_or(false) {
        return Err(TerminalClientError::AlreadyExists {
            session_name: name.clone(),
        });
    }
    Err(TerminalClientError::Creation(anyhow::Error::msg(
        output_failure(D::LABEL, "create session", &output),
    )))
}

fn session_target<D: MultiplexerDriver>(
    target: &TerminalTarget,
) -> Result<&SessionName, TerminalClientError> {
    match target {
        TerminalTarget::MultiplexerSession { session_name } => Ok(session_name),
        TerminalTarget::ProjectShell { .. } => Err(TerminalClientError::UnsupportedTarget {
            adapter: D::LABEL,
            target_kind: "project shell",
        }),
    }
}

impl<D: MultiplexerDriver> TerminalClient for MultiplexerAdapter<D> {
    fn delete(&self, session_name: &SessionName) -> Result<bool, TerminalClientError> {
        if !D::addresses(session_name) {
            return Ok(false);
        }
        self.driver
            .delete_session(session_name)
            .map_err(TerminalClientError::Deletion)
    }

    fn session_names(&self) -> Result<Vec<SessionName>, TerminalClientError> {
        list_session_names(&self.driver)
            .map_err(anyhow::Error::msg)
            .map_err(TerminalClientError::Inspection)
    }

    fn target_exists(&self, target: &TerminalTarget) -> Result<bool, TerminalClientError> {
        has_session(&self.driver, session_target::<D>(target)?)
            .map_err(anyhow::Error::msg)
            .map_err(TerminalClientError::Inspection)
    }

    fn open(
        &self,
        target: &TerminalTarget,
        dimensions: TerminalDimensions,
        visibility: TerminalVisibility,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let session_name = session_target::<D>(target)?;
        let spec = ChildSpec {
            program: self.driver.executable().to_owned(),
            args: D::attach_args(session_name, visibility),
        };
        let process =
            PtyProcess::spawn(&spec, &self.home, dimensions).map_err(TerminalClientError::Open)?;
        let visibility_control = Arc::new(ClientVisibility {
            driver: self.driver.clone(),
            client_tty: process.tty_name(),
        });
        Ok(Box::new(MultiplexerTerminalSession {
            process,
            working_directory: Arc::new(SessionWorkingDirectory {
                driver: self.driver.clone(),
                session_name: session_name.clone(),
            }),
            visibility_control,
        }))
    }

    fn create(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), TerminalClientError> {
        create_detached_session(&self.driver, self.server_start, session_name, directory)
    }

    fn cell_working_directory(
        &self,
        session_name: &SessionName,
        cell: TerminalCell,
    ) -> Result<Option<AbsolutePath>, TerminalClientError> {
        self.driver
            .cell_working_directory(session_name, cell)
            .map_err(TerminalClientError::Inspection)
    }
}

impl<D: MultiplexerDriver> Multiplexer for MultiplexerAdapter<D> {
    fn label(&self) -> &'static str {
        D::LABEL
    }

    fn executable(&self) -> &str {
        self.driver.executable()
    }

    fn executable_on_path(&self) -> bool {
        run_logged_status(
            Command::new(self.driver.executable())
                .arg(D::VERSION_FLAG)
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            ChildProcessVerbosity::Debug,
        )
        .is_ok_and(|status| status.success())
    }

    fn attach_or_create(&self, name: &SessionName) -> Result<(), MultiplexerError> {
        if !D::addresses(name) {
            return Err(MultiplexerError::Name(SessionNameError));
        }
        run_interactive(
            D::LABEL,
            &mut self
                .driver
                .attach_or_create_command(self.server_start, name),
        )
    }
}

struct SessionWorkingDirectory<D> {
    driver: D,
    session_name: SessionName,
}

impl<D: MultiplexerDriver> TerminalWorkingDirectory for SessionWorkingDirectory<D> {
    fn current_directory(&self) -> Result<AbsolutePath, TerminalWorkingDirectoryError> {
        self.driver
            .session_working_directory(&self.session_name)
            .map_err(TerminalWorkingDirectoryError::Inspection)
    }
}

struct ClientVisibility<D> {
    driver: D,
    client_tty: Option<PathBuf>,
}

impl<D: MultiplexerDriver> TerminalVisibilityControl for ClientVisibility<D> {
    fn set_visibility(&self, visibility: TerminalVisibility) -> anyhow::Result<()> {
        let client_tty = self
            .client_tty
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("the attachment's terminal has no device name"))?;
        self.driver.set_client_visibility(client_tty, visibility)
    }
}

struct MultiplexerTerminalSession {
    process: PtyProcess,
    working_directory: Arc<dyn TerminalWorkingDirectory>,
    visibility_control: Arc<dyn TerminalVisibilityControl>,
}

impl TerminalSession for MultiplexerTerminalSession {
    fn take_io(&mut self) -> Option<TerminalIo> {
        self.process.take_io()
    }

    fn working_directory(&self) -> Arc<dyn TerminalWorkingDirectory> {
        self.working_directory.clone()
    }

    fn visibility_control(&self) -> Arc<dyn TerminalVisibilityControl> {
        self.visibility_control.clone()
    }

    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        self.process.resize(dimensions)
    }

    fn shutdown(self: Box<Self>) {
        self.process.shutdown();
    }
}
