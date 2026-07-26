use std::path::{Path, PathBuf};

use models::{Project, SessionName};
use thiserror::Error;

use crate::ports::{
    FileSystem, ProjectClient, TerminalClient, TerminalClientError, TerminalSession, TerminalTarget,
};

pub struct OpenTerminal {
    pub name: SessionName,
    pub cwd: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalMode {
    Attach,
    Shell,
}

pub struct OpenedTerminal {
    pub session: Box<dyn TerminalSession>,
    pub mode: TerminalMode,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("working directory does not exist: {path}")]
    WorkingDirectoryNotFound { path: String },
    #[error(transparent)]
    Terminal(#[from] TerminalClientError),
}

pub fn execute(
    command: OpenTerminal,
    terminal: &dyn TerminalClient,
    projects: &dyn ProjectClient,
    file_system: &dyn FileSystem,
) -> Result<OpenedTerminal, Error> {
    let OpenTerminal { name, cwd } = command;
    let requested_cwd = cwd.as_deref().map(Path::new);
    if let Some(path) = requested_cwd
        && !file_system
            .metadata(path)
            .is_ok_and(|metadata| metadata.is_dir)
    {
        return Err(Error::WorkingDirectoryNotFound {
            path: path.to_string_lossy().into_owned(),
        });
    }

    let live_sessions = terminal.live_sessions();
    let projects = projects.list_projects().unwrap_or_default();
    let home = file_system.home_dir();
    let target = choose_target(
        &name,
        requested_cwd,
        &live_sessions,
        &projects,
        home.as_deref(),
    );
    let mode = match target {
        TerminalTarget::Attach(_) => TerminalMode::Attach,
        TerminalTarget::LoginShell { .. } => TerminalMode::Shell,
    };
    let session = terminal.open(&target)?;

    Ok(OpenedTerminal { session, mode })
}

fn choose_target(
    name: &SessionName,
    requested_cwd: Option<&Path>,
    live_sessions: &[SessionName],
    projects: &[Project],
    home: Option<&Path>,
) -> TerminalTarget {
    if let Some(cwd) = requested_cwd {
        return TerminalTarget::LoginShell {
            cwd: cwd.to_path_buf(),
        };
    }
    if live_sessions.contains(name) {
        return TerminalTarget::Attach(name.clone());
    }
    let cwd = projects
        .iter()
        .find(|project| project.session_name() == name)
        .map_or_else(
            || home.map_or_else(|| PathBuf::from("/"), Path::to_path_buf),
            |project| project.path().to_path_buf(),
        );
    TerminalTarget::LoginShell { cwd }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    use models::{Project, SessionName};

    use super::{Error, OpenTerminal, TerminalMode};
    use crate::{
        ports::{
            FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
            FileSystemRoot, FileSystemRootError, OpenedPath, ProjectClient, ProjectClientError,
            TerminalClient, TerminalClientError, TerminalSession, TerminalTarget,
        },
        terminal::open_terminal,
    };

    struct ProjectClientStub {
        response: Mutex<Option<Result<Vec<Project>, ProjectClientError>>>,
    }

    impl ProjectClientStub {
        fn returning(response: Result<Vec<Project>, ProjectClientError>) -> Self {
            Self {
                response: Mutex::new(Some(response)),
            }
        }
    }

    impl ProjectClient for ProjectClientStub {
        fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
            self.response
                .lock()
                .expect("project response lock")
                .take()
                .expect("project discovery called exactly once")
        }
    }

    struct FileSystemStub {
        home: Option<PathBuf>,
        directories: HashSet<PathBuf>,
    }

    impl FileSystemStub {
        fn new(home: Option<&str>, directories: &[&str]) -> Self {
            Self {
                home: home.map(PathBuf::from),
                directories: directories.iter().map(PathBuf::from).collect(),
            }
        }
    }

    impl FileSystem for FileSystemStub {
        fn home_dir(&self) -> Option<PathBuf> {
            self.home.clone()
        }

        fn canonicalize(&self, _path: &Path) -> Result<PathBuf, FileSystemError> {
            panic!("canonicalize is not part of terminal opening")
        }

        fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
            if self.directories.contains(path) {
                return Ok(FileMetadata {
                    is_dir: true,
                    is_file: false,
                    len: 0,
                    modified: None,
                });
            }

            Err(FileSystemError::new(
                FileSystemErrorKind::NotFound,
                format!("{} does not exist", path.display()),
            ))
        }

        fn read_dir(&self, _path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
            panic!("read_dir is not part of terminal opening")
        }

        fn read(&self, _path: &Path) -> Result<Vec<u8>, FileSystemError> {
            panic!("read is not part of terminal opening")
        }

        fn open(&self, _path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
            panic!("open is not part of terminal opening")
        }

        fn open_root(&self, _path: &Path) -> Result<Arc<dyn FileSystemRoot>, FileSystemRootError> {
            panic!("open_root is not part of terminal opening")
        }
    }

    struct TerminalSessionStub;

    impl TerminalSession for TerminalSessionStub {
        fn take_reader(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
            panic!("the operation must not consume the terminal session")
        }

        fn input(&self) -> std::sync::mpsc::Sender<Vec<u8>> {
            panic!("the operation must not write to the terminal session")
        }

        fn resize(&self, _cols: u16, _rows: u16) {
            panic!("the operation must not resize the terminal session")
        }

        fn child_pid(&self) -> Option<u32> {
            panic!("the operation must not inspect the terminal child")
        }

        fn shutdown(self: Box<Self>) {
            panic!("the operation must not shut down the terminal session")
        }
    }

    struct TerminalClientStub {
        live_sessions: Vec<SessionName>,
        open_error: Option<String>,
        opened: Mutex<Vec<TerminalTarget>>,
    }

    impl TerminalClientStub {
        fn new(live_sessions: &[&str]) -> Self {
            Self {
                live_sessions: live_sessions.iter().map(|raw| name(raw)).collect(),
                open_error: None,
                opened: Mutex::new(Vec::new()),
            }
        }

        fn failing(message: &str) -> Self {
            Self {
                live_sessions: Vec::new(),
                open_error: Some(message.to_owned()),
                opened: Mutex::new(Vec::new()),
            }
        }

        fn only_opened_target(&self) -> TerminalTarget {
            let opened = self.opened.lock().expect("opened target lock");
            assert_eq!(opened.len(), 1, "terminal opens exactly once");
            opened[0].clone()
        }
    }

    impl TerminalClient for TerminalClientStub {
        fn live_sessions(&self) -> Vec<SessionName> {
            self.live_sessions.clone()
        }

        fn open(
            &self,
            target: &TerminalTarget,
        ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
            self.opened
                .lock()
                .expect("opened target lock")
                .push(target.clone());
            if let Some(message) = &self.open_error {
                return Err(TerminalClientError::Open {
                    message: message.clone(),
                });
            }
            Ok(Box::new(TerminalSessionStub))
        }
    }

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).expect("test session name is valid")
    }

    fn project(path: &str, session_name: &str) -> Project {
        Project::try_new(PathBuf::from(path), session_name).expect("test project is valid")
    }

    fn command(name: &str, cwd: Option<&str>) -> OpenTerminal {
        OpenTerminal {
            name: self::name(name),
            cwd: cwd.map(str::to_owned),
        }
    }

    fn no_projects() -> ProjectClientStub {
        ProjectClientStub::returning(Ok(Vec::new()))
    }

    #[test]
    fn explicit_valid_cwd_opens_login_shell_there() {
        let terminal = TerminalClientStub::new(&["work"]);
        let projects = no_projects();
        let file_system = FileSystemStub::new(Some("/home/user"), &["/requested"]);

        let opened = open_terminal::execute(
            command("work", Some("/requested")),
            &terminal,
            &projects,
            &file_system,
        )
        .expect("valid working directory opens");

        assert_eq!(opened.mode, TerminalMode::Shell);
        assert_eq!(
            terminal.only_opened_target(),
            TerminalTarget::LoginShell {
                cwd: PathBuf::from("/requested")
            }
        );
    }

    #[test]
    fn explicit_missing_cwd_returns_working_directory_not_found() {
        let terminal = TerminalClientStub::new(&[]);
        let projects = no_projects();
        let file_system = FileSystemStub::new(Some("/home/user"), &[]);

        let Err(error) = open_terminal::execute(
            command("work", Some("/missing")),
            &terminal,
            &projects,
            &file_system,
        ) else {
            panic!("missing working directory is rejected");
        };

        assert!(matches!(
            error,
            Error::WorkingDirectoryNotFound { path } if path == "/missing"
        ));
        assert!(
            terminal
                .opened
                .lock()
                .expect("opened target lock")
                .is_empty()
        );
    }

    #[test]
    fn live_session_attaches_without_creating() {
        let terminal = TerminalClientStub::new(&["work"]);
        let projects = no_projects();
        let file_system = FileSystemStub::new(Some("/home/user"), &[]);

        let opened =
            open_terminal::execute(command("work", None), &terminal, &projects, &file_system)
                .expect("live session attaches");

        assert_eq!(opened.mode, TerminalMode::Attach);
        assert_eq!(
            terminal.only_opened_target(),
            TerminalTarget::Attach(name("work"))
        );
    }

    #[test]
    fn project_match_opens_its_directory() {
        let terminal = TerminalClientStub::new(&[]);
        let projects =
            ProjectClientStub::returning(Ok(vec![project("/home/user/projects/work", "work")]));
        let file_system = FileSystemStub::new(Some("/home/user"), &[]);

        let opened =
            open_terminal::execute(command("work", None), &terminal, &projects, &file_system)
                .expect("project terminal opens");

        assert_eq!(opened.mode, TerminalMode::Shell);
        assert_eq!(
            terminal.only_opened_target(),
            TerminalTarget::LoginShell {
                cwd: PathBuf::from("/home/user/projects/work")
            }
        );
    }

    #[test]
    fn project_discovery_failure_falls_through_to_home() {
        let terminal = TerminalClientStub::new(&[]);
        let projects = ProjectClientStub::returning(Err(ProjectClientError::Unavailable {
            message: "loom unavailable".to_owned(),
        }));
        let file_system = FileSystemStub::new(Some("/home/user"), &[]);

        let opened =
            open_terminal::execute(command("work", None), &terminal, &projects, &file_system)
                .expect("project failure falls back");

        assert_eq!(opened.mode, TerminalMode::Shell);
        assert_eq!(
            terminal.only_opened_target(),
            TerminalTarget::LoginShell {
                cwd: PathBuf::from("/home/user")
            }
        );
    }

    #[test]
    fn no_project_match_opens_home() {
        let terminal = TerminalClientStub::new(&[]);
        let projects =
            ProjectClientStub::returning(Ok(vec![project("/home/user/projects/other", "other")]));
        let file_system = FileSystemStub::new(Some("/home/user"), &[]);

        let opened =
            open_terminal::execute(command("work", None), &terminal, &projects, &file_system)
                .expect("unknown terminal opens at home");

        assert_eq!(opened.mode, TerminalMode::Shell);
        assert_eq!(
            terminal.only_opened_target(),
            TerminalTarget::LoginShell {
                cwd: PathBuf::from("/home/user")
            }
        );
    }

    #[test]
    fn missing_home_opens_root() {
        let terminal = TerminalClientStub::new(&[]);
        let projects = no_projects();
        let file_system = FileSystemStub::new(None, &[]);

        let opened =
            open_terminal::execute(command("work", None), &terminal, &projects, &file_system)
                .expect("missing home falls back to root");

        assert_eq!(opened.mode, TerminalMode::Shell);
        assert_eq!(
            terminal.only_opened_target(),
            TerminalTarget::LoginShell {
                cwd: PathBuf::from("/")
            }
        );
    }

    #[test]
    fn terminal_open_failure_propagates() {
        let terminal = TerminalClientStub::failing("pty unavailable");
        let projects = no_projects();
        let file_system = FileSystemStub::new(Some("/home/user"), &[]);

        let Err(error) =
            open_terminal::execute(command("work", None), &terminal, &projects, &file_system)
        else {
            panic!("terminal failure propagates");
        };

        assert!(matches!(
            error,
            Error::Terminal(TerminalClientError::Open { message })
                if message == "pty unavailable"
        ));
    }
}
