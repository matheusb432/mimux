//! Direct login-shell terminal adapter.

use mimux_models::terminal::dimensions::TerminalDimensions;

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
        let shell = ManagedShell::spawn(directory.as_path(), &child_label, dimensions)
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
            .resize(dimensions.columns(), dimensions.rows())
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

    fn create(&self, target: &TerminalTarget) -> Result<(), TerminalClientError> {
        let (session_name, directory) = project_shell_target(target)?;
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
        SessionName::try_new("work").unwrap()
    }

    #[test]
    fn availability_tracks_the_project_directory() {
        let client = LocalShellTerminalClient::default();
        let directory = tempfile::tempdir().unwrap();
        let available = TerminalTarget::ProjectShell {
            session_name: name(),
            directory: ProjectPath::try_new(directory.path()).unwrap(),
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

    #[test]
    fn session_inventory_contains_only_created_shells() {
        let directory = tempfile::tempdir().unwrap();
        let client = LocalShellTerminalClient::default();
        let first = TerminalTarget::ProjectShell {
            session_name: name(),
            directory: ProjectPath::try_new(directory.path()).unwrap(),
        };
        let second = TerminalTarget::ProjectShell {
            session_name: SessionName::try_new("work-1").unwrap(),
            directory: ProjectPath::try_new(directory.path()).unwrap(),
        };

        assert!(client.session_names().unwrap().is_empty());
        client.create(&second).unwrap();
        assert_eq!(
            client.session_names().unwrap(),
            [SessionName::try_new("work-1").unwrap()]
        );
        client.create(&first).unwrap();
        assert_eq!(
            client.session_names().unwrap(),
            [name(), SessionName::try_new("work-1").unwrap()]
        );
    }
}
