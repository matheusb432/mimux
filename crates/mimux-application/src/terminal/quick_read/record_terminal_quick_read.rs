use std::path::{Component, Path, PathBuf};

use mimux_models::RecentFilePath;
use mimux_wire::terminal::quick_read::TerminalQuickReadBatch;

use super::TerminalQuickReadSessionState;
use crate::ports::{FileSystemProbe, TerminalWorkingDirectory};

#[derive(Debug)]
pub struct RecordTerminalQuickRead {
    pub candidates: TerminalQuickReadBatch,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RecordTerminalQuickReadOk {
    Recorded,
    Unchanged,
}

#[cqrsy::command]
pub fn execute(
    command: RecordTerminalQuickRead,
    session: &mut TerminalQuickReadSessionState,
    working_directory: &dyn TerminalWorkingDirectory,
    file_system: &impl FileSystemProbe,
) -> RecordTerminalQuickReadOk {
    let candidates = command
        .candidates
        .into_iter()
        .filter(|candidate| session.policy.allows(Path::new(candidate.as_str())))
        .collect::<Vec<_>>();
    let needs_working_directory = candidates.iter().any(|candidate| {
        !Path::new(candidate.as_str()).is_absolute() && home_relative(candidate.as_str()).is_none()
    });
    let working_directory = needs_working_directory
        .then(|| working_directory.current_directory().ok())
        .flatten();
    let paths = candidates
        .into_iter()
        .filter_map(|candidate| {
            resolve_recent_file(
                candidate.as_str(),
                working_directory
                    .as_ref()
                    .map(mimux_models::files::AbsolutePath::as_path),
                file_system,
                &mut session.home_directory,
            )
        })
        .collect::<Vec<_>>();
    if session.sessions.record(&session.session_name, paths) {
        RecordTerminalQuickReadOk::Recorded
    } else {
        RecordTerminalQuickReadOk::Unchanged
    }
}

fn resolve_recent_file(
    candidate: &str,
    working_directory: Option<&Path>,
    file_system: &impl FileSystemProbe,
    home_directory: &mut Option<PathBuf>,
) -> Option<RecentFilePath> {
    let candidate_path = Path::new(candidate);
    let absolute = if candidate_path.is_absolute() {
        candidate_path.to_path_buf()
    } else if let Some(home_relative) = home_relative(candidate) {
        if home_directory.is_none() {
            *home_directory = file_system.home_dir();
        }
        home_directory.as_ref()?.join(home_relative)
    } else {
        working_directory?.join(candidate_path)
    };
    let absolute = normalize_absolute_path(&absolute)?;
    if !file_system
        .metadata(&absolute)
        .is_ok_and(|metadata| metadata.is_file)
    {
        return None;
    }
    RecentFilePath::try_new(absolute).ok()
}

fn normalize_absolute_path(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(segment) => normalized.push(segment),
        }
    }
    Some(normalized)
}

fn home_relative(candidate: &str) -> Option<&str> {
    candidate.strip_prefix("~/").or_else(|| {
        cfg!(target_os = "windows")
            .then(|| candidate.strip_prefix("~\\"))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use mimux_models::SessionName;
    use mimux_wire::terminal::quick_read::{TerminalQuickReadCandidate, TerminalQuickReadIngestor};

    use super::*;
    use crate::{
        ports::{
            FileMetadata, FileSystemError, FileSystemErrorKind, TerminalWorkingDirectoryError,
        },
        terminal::quick_read::{
            TerminalQuickReadSessionState, TerminalQuickReadSessions, record_terminal_quick_read,
        },
    };

    struct FixedWorkingDirectory {
        path: PathBuf,
        calls: AtomicUsize,
    }

    impl TerminalWorkingDirectory for FixedWorkingDirectory {
        fn current_directory(
            &self,
        ) -> Result<mimux_models::files::AbsolutePath, TerminalWorkingDirectoryError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            mimux_models::files::AbsolutePath::try_new(self.path.clone())
                .map_err(|error| TerminalWorkingDirectoryError::Inspection(error.into()))
        }
    }

    struct TestFileSystem {
        home_directory: Option<PathBuf>,
        regular_files: HashSet<PathBuf>,
        directories: HashSet<PathBuf>,
        home_directory_calls: AtomicUsize,
        metadata_calls: AtomicUsize,
    }

    impl FileSystemProbe for TestFileSystem {
        fn home_dir(&self) -> Option<PathBuf> {
            self.home_directory_calls.fetch_add(1, Ordering::Relaxed);
            self.home_directory.clone()
        }

        fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
            self.metadata_calls.fetch_add(1, Ordering::Relaxed);
            match (
                self.regular_files.contains(path),
                self.directories.contains(path),
            ) {
                (true, _) => Ok(test_metadata(true)),
                (false, true) => Ok(test_metadata(false)),
                (false, false) => Err(FileSystemError::new(
                    FileSystemErrorKind::NotFound,
                    "missing test path",
                )),
            }
        }
    }

    fn test_metadata(is_file: bool) -> FileMetadata {
        FileMetadata {
            is_dir: !is_file,
            is_file,
            len: 0,
            modified: None,
        }
    }

    fn candidate(path: &str) -> TerminalQuickReadCandidate {
        let mut ingestor = TerminalQuickReadIngestor::new();
        let candidates = ingestor.ingest(format!("{path}\n").as_bytes());
        assert_eq!(candidates.len(), 1);
        candidates.into_iter().next().unwrap()
    }

    #[cfg(unix)]
    fn file_system(home_directory: &Path, regular_files: &[&Path]) -> TestFileSystem {
        TestFileSystem {
            home_directory: Some(home_directory.to_path_buf()),
            regular_files: regular_files
                .iter()
                .map(|path| (*path).to_path_buf())
                .collect(),
            directories: HashSet::new(),
            home_directory_calls: AtomicUsize::new(0),
            metadata_calls: AtomicUsize::new(0),
        }
    }

    fn record(
        candidate_path: &str,
        session: &mut TerminalQuickReadSessionState,
        working_directory: &dyn TerminalWorkingDirectory,
        file_system: &impl FileSystemProbe,
    ) -> RecordTerminalQuickReadOk {
        let mut candidates = TerminalQuickReadBatch::default();
        candidates.push(candidate(candidate_path));
        record_terminal_quick_read::execute(
            RecordTerminalQuickRead { candidates },
            session,
            working_directory,
            file_system,
        )
    }

    #[cfg(unix)]
    #[test]
    fn rejected_extensions_and_disabled_projects_skip_all_external_capabilities() {
        use mimux_models::{ProjectQuickReadMode, ProjectQuickReadPolicy, ViewableFileExtensions};
        let files = file_system(Path::new("/home/test"), &[]);
        let working_directory = FixedWorkingDirectory {
            path: PathBuf::from("/project"),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let name = SessionName::try_new("work".to_owned()).unwrap();
        let _updates = sessions.subscribe(&name);
        let mut session = TerminalQuickReadSessionState::new(name, sessions);
        for mode in [
            ProjectQuickReadMode::Include,
            ProjectQuickReadMode::Exclude,
            ProjectQuickReadMode::Disabled,
        ] {
            let selected = match mode {
                ProjectQuickReadMode::Include => "rs",
                _ => "md",
            };
            session.configure(ProjectQuickReadPolicy::new(
                mode,
                ViewableFileExtensions::try_new(vec![selected.to_owned()]).unwrap(),
            ));
            for path in ["relative.MD", "~/home.md", "/outside/note.md"] {
                assert_eq!(
                    record(path, &mut session, &working_directory, &files),
                    RecordTerminalQuickReadOk::Unchanged
                );
            }
        }
        assert_eq!(working_directory.calls.load(Ordering::Relaxed), 0);
        assert_eq!(files.home_directory_calls.load(Ordering::Relaxed), 0);
        assert_eq!(files.metadata_calls.load(Ordering::Relaxed), 0);
    }

    #[cfg(unix)]
    #[test]
    fn policy_changes_prune_shared_history_and_prevent_stale_recorders_from_restoring_it() {
        use mimux_models::{ProjectQuickReadMode, ProjectQuickReadPolicy, ViewableFileExtensions};
        let files = file_system(
            Path::new("/home/test"),
            &[Path::new("/project/note.md"), Path::new("/project/code.rs")],
        );
        let working_directory = FixedWorkingDirectory {
            path: PathBuf::from("/project"),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let name = SessionName::try_new("work".to_owned()).unwrap();
        let updates = sessions.subscribe(&name);
        let mut active = TerminalQuickReadSessionState::new(name.clone(), sessions.clone());
        let mut stale = TerminalQuickReadSessionState::new(name, sessions);
        for path in ["/project/note.md", "/project/code.rs"] {
            record(path, &mut active, &working_directory, &files);
        }
        active.configure(ProjectQuickReadPolicy::new(
            ProjectQuickReadMode::Include,
            ViewableFileExtensions::try_new(vec!["md".to_owned()]).unwrap(),
        ));
        assert_eq!(
            updates
                .snapshot()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["/project/note.md"]
        );
        assert_eq!(
            record("/project/code.rs", &mut stale, &working_directory, &files),
            RecordTerminalQuickReadOk::Unchanged
        );
        active.configure(ProjectQuickReadPolicy::new(
            ProjectQuickReadMode::Disabled,
            ViewableFileExtensions::default(),
        ));
        assert!(updates.snapshot().is_empty());
        assert_eq!(
            record("/project/note.md", &mut stale, &working_directory, &files),
            RecordTerminalQuickReadOk::Unchanged
        );
    }

    #[cfg(unix)]
    #[test]
    fn repeated_relative_candidates_share_one_directory_lookup_and_metadata_check() {
        let first = Path::new("/project/first.md");
        let second = Path::new("/project/second.md");
        let file_system = file_system(Path::new("/home/test"), &[first, second]);
        let working_directory = FixedWorkingDirectory {
            path: PathBuf::from("/project"),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let session_name = SessionName::try_new("work".to_owned()).unwrap();
        let updates = sessions.subscribe(&session_name);
        let mut session = TerminalQuickReadSessionState::new(session_name, sessions);
        let mut candidates = TerminalQuickReadBatch::default();
        for _ in 0..100 {
            for path in ["missing.log", "first.md", "second.md", "first.md"] {
                candidates.push(candidate(path));
            }
        }

        assert_eq!(
            execute(
                RecordTerminalQuickRead { candidates },
                &mut session,
                &working_directory,
                &file_system
            ),
            RecordTerminalQuickReadOk::Recorded
        );
        assert_eq!(
            updates
                .snapshot()
                .iter()
                .map(RecentFilePath::as_path)
                .collect::<Vec<_>>(),
            [first, second]
        );
        assert_eq!(working_directory.calls.load(Ordering::Relaxed), 1);
        assert_eq!(file_system.metadata_calls.load(Ordering::Relaxed), 3);
    }

    #[cfg(unix)]
    #[test]
    fn command_resolves_relative_home_and_absolute_paths_with_only_required_capabilities() {
        let project = Path::new("/project");
        let home = Path::new("/home/test");
        let relative = Path::new("/project/docs/spec.md");
        let home_first = Path::new("/home/test/notes/first.md");
        let home_second = Path::new("/home/test/notes/second.md");
        let absolute = Path::new("/outside/main.rs");
        let file_system = file_system(home, &[relative, home_first, home_second, absolute]);
        let working_directory = FixedWorkingDirectory {
            path: project.to_path_buf(),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let session_name = SessionName::try_new("work".to_owned()).unwrap();
        let updates = sessions.subscribe(&session_name);
        let mut session = TerminalQuickReadSessionState::new(session_name, sessions);

        record(
            "docs/../docs/spec.md",
            &mut session,
            &working_directory,
            &file_system,
        );
        record(
            "~/notes/first.md",
            &mut session,
            &working_directory,
            &file_system,
        );
        record(
            "~/notes/second.md",
            &mut session,
            &working_directory,
            &file_system,
        );
        record(
            "/outside/main.rs",
            &mut session,
            &working_directory,
            &file_system,
        );

        assert_eq!(
            updates
                .snapshot()
                .iter()
                .map(RecentFilePath::as_path)
                .collect::<Vec<_>>(),
            [absolute, home_second, home_first, relative]
        );
        assert_eq!(working_directory.calls.load(Ordering::Relaxed), 1);
        assert_eq!(file_system.home_directory_calls.load(Ordering::Relaxed), 1);
        assert_eq!(file_system.metadata_calls.load(Ordering::Relaxed), 4);
    }

    #[cfg(unix)]
    #[test]
    fn command_accepts_any_extension_and_leaves_history_unchanged_for_non_files() {
        let project = Path::new("/project");
        let markdown = Path::new("/project/spec.md");
        let rust = Path::new("/project/main.rs");
        let directory = Path::new("/project/archive.zip");
        let mut file_system = file_system(Path::new("/home/test"), &[markdown, rust]);
        file_system.directories.insert(directory.to_path_buf());
        let working_directory = FixedWorkingDirectory {
            path: project.to_path_buf(),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let session_name = SessionName::try_new("work".to_owned()).unwrap();
        let updates = sessions.subscribe(&session_name);
        let mut session = TerminalQuickReadSessionState::new(session_name, sessions);

        assert_eq!(
            record("spec.md", &mut session, &working_directory, &file_system),
            RecordTerminalQuickReadOk::Recorded
        );
        record("main.rs", &mut session, &working_directory, &file_system);
        assert_eq!(
            record(
                "archive.zip",
                &mut session,
                &working_directory,
                &file_system,
            ),
            RecordTerminalQuickReadOk::Unchanged
        );
        assert_eq!(
            record(
                "missing.toml",
                &mut session,
                &working_directory,
                &file_system,
            ),
            RecordTerminalQuickReadOk::Unchanged
        );

        assert_eq!(
            updates
                .snapshot()
                .iter()
                .map(RecentFilePath::as_path)
                .collect::<Vec<_>>(),
            [rust, markdown]
        );
    }

    #[test]
    fn command_ignores_home_relative_paths_when_the_home_directory_is_unavailable() {
        let file_system = TestFileSystem {
            home_directory: None,
            regular_files: HashSet::new(),
            directories: HashSet::new(),
            home_directory_calls: AtomicUsize::new(0),
            metadata_calls: AtomicUsize::new(0),
        };
        let working_directory = FixedWorkingDirectory {
            path: PathBuf::from("/project"),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let session_name = SessionName::try_new("work".to_owned()).unwrap();
        let updates = sessions.subscribe(&session_name);
        let mut session = TerminalQuickReadSessionState::new(session_name, sessions);

        record(
            "~/root-note.md",
            &mut session,
            &working_directory,
            &file_system,
        );

        assert!(updates.snapshot().iter().next().is_none());
        assert_eq!(working_directory.calls.load(Ordering::Relaxed), 0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn normalizes_windows_drive_paths_without_discarding_the_prefix() {
        assert_eq!(
            normalize_absolute_path(Path::new(r"C:\work\mimux\..\README.md")),
            Some(PathBuf::from(r"C:\work\README.md"))
        );
    }
}
