use std::path::{Component, Path, PathBuf};

use mimux_models::RecentFilePath;

use super::{TerminalQuickReadCandidate, TerminalQuickReadSessionState};
use crate::ports::{FileSystem, TerminalWorkingDirectory};

#[derive(Debug)]
pub struct RecordTerminalQuickRead {
    pub candidate: TerminalQuickReadCandidate,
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
    file_system: &impl FileSystem,
) -> RecordTerminalQuickReadOk {
    let TerminalQuickReadCandidate {
        preferred,
        fallbacks,
    } = command.candidate;
    if let Some(preferred) = preferred
        && let Some(path) = resolve_recent_file(
            &preferred,
            working_directory,
            file_system,
            &mut session.home_directory,
        )
    {
        return record_path(session, path);
    }

    let mut recorded = false;
    for fallback in fallbacks {
        let Some(path) = resolve_recent_file(
            &fallback,
            working_directory,
            file_system,
            &mut session.home_directory,
        ) else {
            continue;
        };
        recorded |= session.sessions.record(&session.session_name, path);
    }
    if recorded {
        RecordTerminalQuickReadOk::Recorded
    } else {
        RecordTerminalQuickReadOk::Unchanged
    }
}

fn record_path(
    session: &TerminalQuickReadSessionState,
    path: RecentFilePath,
) -> RecordTerminalQuickReadOk {
    if session.sessions.record(&session.session_name, path) {
        RecordTerminalQuickReadOk::Recorded
    } else {
        RecordTerminalQuickReadOk::Unchanged
    }
}

fn resolve_recent_file(
    candidate: &str,
    working_directory: &dyn TerminalWorkingDirectory,
    file_system: &impl FileSystem,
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
        working_directory
            .current_directory()
            .ok()?
            .join(candidate_path)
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
        fn current_directory(&self) -> Result<PathBuf, TerminalWorkingDirectoryError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(self.path.clone())
        }
    }

    struct TestFileSystem {
        home_directory: Option<PathBuf>,
        regular_files: HashSet<PathBuf>,
        directories: HashSet<PathBuf>,
        home_directory_calls: AtomicUsize,
        metadata_calls: AtomicUsize,
    }

    impl FileSystem for TestFileSystem {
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
        TerminalQuickReadCandidate {
            preferred: Some(path.to_owned()),
            fallbacks: Vec::new(),
        }
    }

    fn candidate_with_fallbacks(preferred: &str, fallbacks: &[&str]) -> TerminalQuickReadCandidate {
        TerminalQuickReadCandidate {
            preferred: Some(preferred.to_owned()),
            fallbacks: fallbacks
                .iter()
                .map(|fallback| (*fallback).to_owned())
                .collect(),
        }
    }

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
        file_system: &impl FileSystem,
    ) -> RecordTerminalQuickReadOk {
        record_terminal_quick_read::execute(
            RecordTerminalQuickRead {
                candidate: candidate(candidate_path),
            },
            session,
            working_directory,
            file_system,
        )
    }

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
        let session_name = SessionName::try_new("work").unwrap();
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
        let session_name = SessionName::try_new("work").unwrap();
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
    fn command_resolves_cursor_fragments_only_when_the_joined_path_is_not_a_file() {
        let project = Path::new("/project");
        let before = Path::new("/project/before.md");
        let after = Path::new("/project/after.md");
        let file_system = file_system(Path::new("/home/test"), &[before, after]);
        let working_directory = FixedWorkingDirectory {
            path: project.to_path_buf(),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let session_name = SessionName::try_new("work").unwrap();
        let updates = sessions.subscribe(&session_name);
        let mut session = TerminalQuickReadSessionState::new(session_name, sessions);

        let result = record_terminal_quick_read::execute(
            RecordTerminalQuickRead {
                candidate: candidate_with_fallbacks(
                    "before.mdafter.md",
                    &["before.md", "after.md"],
                ),
            },
            &mut session,
            &working_directory,
            &file_system,
        );

        assert_eq!(result, RecordTerminalQuickReadOk::Recorded);
        assert_eq!(
            updates
                .snapshot()
                .iter()
                .map(RecentFilePath::as_path)
                .collect::<Vec<_>>(),
            [after, before]
        );
        assert_eq!(file_system.metadata_calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn command_prefers_a_valid_joined_path_over_cursor_fragments() {
        let project = Path::new("/project");
        let joined = Path::new("/project/before.mdafter.md");
        let before = Path::new("/project/before.md");
        let after = Path::new("/project/after.md");
        let file_system = file_system(Path::new("/home/test"), &[joined, before, after]);
        let working_directory = FixedWorkingDirectory {
            path: project.to_path_buf(),
            calls: AtomicUsize::new(0),
        };
        let sessions = TerminalQuickReadSessions::default();
        let session_name = SessionName::try_new("work").unwrap();
        let updates = sessions.subscribe(&session_name);
        let mut session = TerminalQuickReadSessionState::new(session_name, sessions);

        let result = record_terminal_quick_read::execute(
            RecordTerminalQuickRead {
                candidate: candidate_with_fallbacks(
                    "before.mdafter.md",
                    &["before.md", "after.md"],
                ),
            },
            &mut session,
            &working_directory,
            &file_system,
        );

        assert_eq!(result, RecordTerminalQuickReadOk::Recorded);
        assert_eq!(
            updates
                .snapshot()
                .iter()
                .map(RecentFilePath::as_path)
                .collect::<Vec<_>>(),
            [joined]
        );
        assert_eq!(file_system.metadata_calls.load(Ordering::Relaxed), 1);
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
        let session_name = SessionName::try_new("work").unwrap();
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
