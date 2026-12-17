//! Direct login-shell terminal adapter.

use mimux_models::terminal::{
    TerminalInstancePort, TerminalViewer, dimensions::TerminalDimensions,
};

mod session;

use std::{
    collections::HashMap,
    fmt::{self, Debug, Formatter},
    sync::{Arc, Mutex, MutexGuard},
};

use mimux_application::ports::{
    TerminalClient, TerminalClientError, TerminalSession, TerminalTarget,
};
use mimux_models::{ProjectPath, SessionName};
use session::ManagedShell;

const ADAPTER: &str = "shell";

/// Owns named login shells independently from their terminal stream attachments.
#[derive(Clone, Default)]
pub struct LocalShellTerminalClient {
    sessions: Arc<Mutex<HashMap<SessionName, Arc<ManagedShell>>>>,
    instance_port: TerminalInstancePort,
}

impl Debug for LocalShellTerminalClient {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalShellTerminalClient")
            .finish_non_exhaustive()
    }
}

fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn project_shell_directory_exists(directory: &ProjectPath) -> Result<bool, TerminalClientError> {
    match std::fs::metadata(directory.as_path()) {
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(TerminalClientError::Inspection(
            anyhow::Error::new(error).context(format!(
                "inspecting project shell directory {}",
                directory.as_path().display()
            )),
        )),
    }
}

fn project_shell_target(
    target: &TerminalTarget,
) -> Result<(&SessionName, &ProjectPath), TerminalClientError> {
    match target {
        TerminalTarget::ProjectShell {
            session_name,
            directory,
        } => Ok((session_name, directory)),
        TerminalTarget::MultiplexerSession { .. } => Err(TerminalClientError::UnsupportedTarget {
            adapter: ADAPTER,
            target_kind: "multiplexer session",
        }),
    }
}

impl LocalShellTerminalClient {
    /// Starts shells that reach the server instance `instance_port` names.
    #[must_use]
    pub fn with_instance_port(self, instance_port: TerminalInstancePort) -> Self {
        Self {
            instance_port,
            ..self
        }
    }

    fn ensure_shell(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
        dimensions: TerminalDimensions,
        start_error: fn(anyhow::Error) -> TerminalClientError,
    ) -> Result<Arc<ManagedShell>, TerminalClientError> {
        if !project_shell_directory_exists(directory)? {
            return Err(start_error(anyhow::anyhow!(
                "project shell directory is unavailable: {}",
                directory.as_path().display()
            )));
        }
        let mut sessions = lock_recover(&self.sessions);
        if let Some(shell) = sessions.get(session_name).filter(|shell| !shell.is_ended()) {
            return Ok(Arc::clone(shell));
        }
        sessions.remove(session_name);
        let child_label = format!("shell {}", session_name.as_ref());
        let shell = ManagedShell::spawn(
            directory.as_path(),
            &child_label,
            dimensions,
            self.instance_port,
        )
        .map_err(start_error)?;
        sessions.insert(session_name.clone(), Arc::clone(&shell));
        Ok(shell)
    }

    fn remove_ended_shell(&self, session_name: &SessionName, shell: &Arc<ManagedShell>) {
        let mut sessions = lock_recover(&self.sessions);
        if sessions
            .get(session_name)
            .is_some_and(|current| Arc::ptr_eq(current, shell) && current.is_ended())
        {
            sessions.remove(session_name);
        }
    }

    fn attach_once(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
        dimensions: TerminalDimensions,
    ) -> Result<Option<Box<dyn TerminalSession>>, TerminalClientError> {
        let shell = self.ensure_shell(
            session_name,
            directory,
            dimensions,
            TerminalClientError::Open,
        )?;
        shell
            .resize(dimensions)
            .map_err(TerminalClientError::Open)?;
        let attachment = shell.attach();
        if attachment.is_none() {
            self.remove_ended_shell(session_name, &shell);
        }
        Ok(attachment)
    }
}

impl TerminalClient for LocalShellTerminalClient {
    fn delete(&self, session_name: &SessionName) -> Result<bool, TerminalClientError> {
        let shell = lock_recover(&self.sessions).remove(session_name);
        let Some(shell) = shell else {
            return Ok(false);
        };
        shell.shutdown();
        Ok(true)
    }

    fn session_names(&self) -> Result<Vec<SessionName>, TerminalClientError> {
        let mut sessions = lock_recover(&self.sessions);
        let ended = sessions
            .iter()
            .filter(|(_, shell)| shell.is_ended())
            .map(|(session_name, _)| session_name.clone())
            .collect::<Vec<_>>();
        let removed = ended
            .into_iter()
            .filter_map(|session_name| sessions.remove(&session_name))
            .collect::<Vec<_>>();
        let mut names = sessions.keys().cloned().collect::<Vec<_>>();
        drop(sessions);
        drop(removed);
        names.sort_by(|left, right| left.as_ref().cmp(right.as_ref()));
        Ok(names)
    }

    fn target_exists(&self, target: &TerminalTarget) -> Result<bool, TerminalClientError> {
        let (_, directory) = project_shell_target(target)?;
        project_shell_directory_exists(directory)
    }

    fn open(
        &self,
        target: &TerminalTarget,
        dimensions: TerminalDimensions,
        _viewer: TerminalViewer,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let (session_name, directory) = project_shell_target(target)?;
        if let Some(attachment) = self.attach_once(session_name, directory, dimensions)? {
            return Ok(attachment);
        }
        self.attach_once(session_name, directory, dimensions)?
            .ok_or_else(|| {
                TerminalClientError::Open(anyhow::anyhow!(
                    "project shell exited while attaching: {session_name}"
                ))
            })
    }

    fn create(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), TerminalClientError> {
        self.ensure_shell(
            session_name,
            directory,
            TerminalDimensions::default(),
            TerminalClientError::Creation,
        )
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectPath, SessionName};

    use super::*;

    fn name() -> SessionName {
        SessionName::try_new("work".to_owned()).unwrap()
    }

    #[test]
    fn availability_tracks_the_project_directory() {
        let client = LocalShellTerminalClient::default();
        let directory = tempfile::tempdir().unwrap();
        let available = TerminalTarget::ProjectShell {
            session_name: name(),
            directory: ProjectPath::try_new(directory.path().to_path_buf()).unwrap(),
        };
        let missing = TerminalTarget::ProjectShell {
            session_name: name(),
            directory: ProjectPath::try_new(directory.path().join("missing")).unwrap(),
        };
        let file = directory.path().join("file");
        std::fs::write(&file, "not a directory").unwrap();
        let blocked = TerminalTarget::ProjectShell {
            session_name: name(),
            directory: ProjectPath::try_new(file.join("child")).unwrap(),
        };

        assert!(client.target_exists(&available).unwrap());
        assert!(!client.target_exists(&missing).unwrap());
        assert!(!client.target_exists(&blocked).unwrap());
    }

    #[test]
    fn multiplexer_targets_are_rejected_by_the_shell_adapter() {
        let client = LocalShellTerminalClient::default();
        let target = TerminalTarget::MultiplexerSession {
            session_name: name(),
        };

        assert!(matches!(
            client.target_exists(&target),
            Err(TerminalClientError::UnsupportedTarget { .. })
        ));
    }

    #[cfg(target_family = "unix")]
    #[test]
    fn availability_reports_filesystem_errors() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let loop_path = directory.path().join("loop");
        symlink("loop", &loop_path).unwrap();
        let target = TerminalTarget::ProjectShell {
            session_name: name(),
            directory: ProjectPath::try_new(loop_path).unwrap(),
        };
        let client = LocalShellTerminalClient::default();

        assert!(matches!(
            client.target_exists(&target),
            Err(TerminalClientError::Inspection(_))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn exited_shell_leaves_the_inventory() {
        let directory = tempfile::tempdir().unwrap();
        let target = TerminalTarget::ProjectShell {
            session_name: name(),
            directory: ProjectPath::try_new(directory.path()).unwrap(),
        };
        let client = LocalShellTerminalClient::default();
        let mut session = client
            .open(
                &target,
                TerminalDimensions::default(),
                TerminalViewer {
                    visibility: mimux_models::terminal::TerminalVisibility::Shown,
                    phone: false,
                },
            )
            .unwrap();
        let (mut reader, input) = session.take_io().unwrap().into_parts();
        let (output, received) = std::sync::mpsc::channel();
        let pump = std::thread::spawn(move || {
            let mut buffer = [0; 1024];
            while let Ok(count @ 1..) = reader.read(&mut buffer)
                && output.send(buffer[..count].to_vec()).is_ok()
            {}
        });
        // The pseudo console withholds input until the terminal reports its cursor position.
        let mut startup = Vec::new();
        while !startup.windows(4).any(|window| window == b"\x1b[6n") {
            let chunk = received
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            startup.extend(chunk);
        }
        input
            .try_send(mimux_application::ports::TerminalInputFrame::Typed(
                b"\x1b[1;1Rexit\r".to_vec(),
            ))
            .unwrap();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !client.session_names().unwrap().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the exited shell is still registered"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        drop(received);
        pump.join().unwrap();
    }

    #[test]
    fn session_inventory_contains_only_created_shells() {
        let directory = tempfile::tempdir().unwrap();
        let directory = ProjectPath::try_new(directory.path().to_path_buf()).unwrap();
        let client = LocalShellTerminalClient::default();

        assert_eq!(
            client.session_names().unwrap(),
            Vec::<mimux_models::terminal::SessionName>::new()
        );
        client
            .create(
                &SessionName::try_new("work-1".to_owned()).unwrap(),
                &directory,
            )
            .unwrap();
        assert_eq!(
            client.session_names().unwrap(),
            [SessionName::try_new("work-1".to_owned()).unwrap()]
        );
        client.create(&name(), &directory).unwrap();
        assert_eq!(
            client.session_names().unwrap(),
            [name(), SessionName::try_new("work-1".to_owned()).unwrap()]
        );
    }
}
