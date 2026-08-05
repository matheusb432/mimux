use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use mimux_models::SessionName;

use super::{
    absolute_path,
    access::{self, AuthorizedPath, FileAccess, OpenError},
};
use crate::ports::{
    AppDbStore, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
    ProjectClient,
};

#[derive(Debug)]
pub struct ListDirectory {
    pub path: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryEntryKind {
    Directory,
    File,
    SymlinkDirectory,
    SymlinkFile,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: DirectoryEntryKind,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileAccessRoot {
    pub label: String,
    pub path: PathBuf,
    pub project_session_name: SessionName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryListing {
    ProfileRoot {
        roots: Vec<FileAccessRoot>,
    },
    Directory {
        path: PathBuf,
        parent: Option<PathBuf>,
        root: Option<FileAccessRoot>,
        entries: Vec<DirectoryEntry>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("no home directory")]
    NoHomeDirectory,
    #[error("path must be absolute")]
    PathMustBeAbsolute { path: String },
    #[error("{message}")]
    NotFound { path: String, message: String },
    #[error("{message}")]
    PermissionDenied { path: String, message: String },
    #[error("{message}")]
    Unexpected { path: String, message: String },
    #[error("not a directory")]
    NotDirectory { path: String },
    #[error("access denied")]
    AccessDenied { path: String },
    #[error("project source is unavailable: {message}")]
    ProjectSourceUnavailable { message: String },
    #[error("database failure: {message}")]
    Database { message: String },
}

impl Error {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::NoHomeDirectory
            | Self::ProjectSourceUnavailable { .. }
            | Self::Database { .. } => "",
            Self::PathMustBeAbsolute { path }
            | Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotDirectory { path }
            | Self::AccessDenied { path } => path,
        }
    }

    fn from_file_system(path: String, error: FileSystemError) -> Self {
        match error.kind {
            FileSystemErrorKind::NotFound => Self::NotFound {
                path,
                message: error.message,
            },
            FileSystemErrorKind::PermissionDenied => Self::PermissionDenied {
                path,
                message: error.message,
            },
            FileSystemErrorKind::Unexpected => Self::Unexpected {
                path,
                message: error.message,
            },
        }
    }

    fn from_access(error: access::Error) -> Self {
        match error {
            access::Error::Database { message } => Self::Database { message },
            access::Error::ProjectSourceUnavailable { message } => {
                Self::ProjectSourceUnavailable { message }
            }
            access::Error::FileAccessUnavailable { message } => Self::ProjectSourceUnavailable {
                message: format!("file access capability is unavailable: {message}"),
            },
        }
    }
}

pub async fn execute(
    query: ListDirectory,
    database: &impl AppDbStore,
    projects: &dyn ProjectClient,
    file_system: &dyn FileSystem,
) -> Result<DirectoryListing, Error> {
    let requested = query
        .path
        .map(|raw| {
            let Some(path) = absolute_path(&raw) else {
                return Err(Error::PathMustBeAbsolute { path: raw });
            };
            Ok((raw, path))
        })
        .transpose()?;
    let access = access::resolve(database, projects, file_system)
        .await
        .map_err(Error::from_access)?;
    if requested.is_none()
        && let Some(roots) = access.roots()
    {
        return Ok(DirectoryListing::ProfileRoot { roots });
    }

    let (raw, requested) = match requested {
        Some(requested) => requested,
        None => requested_home(file_system)?,
    };
    list_path(&raw, &requested, &access, file_system)
}

fn list_path(
    raw: &str,
    requested: &Path,
    access: &FileAccess,
    file_system: &dyn FileSystem,
) -> Result<DirectoryListing, Error> {
    let opened = access
        .open(requested, file_system)
        .map_err(|error| from_open_error(raw, error))?;
    let canonical = opened.handle.path().to_path_buf();
    let authorization = opened.authorization;
    let root = match authorization {
        AuthorizedPath::AllFiles => None,
        AuthorizedPath::Profile(root) => Some(root),
    };
    let metadata = opened.handle.metadata();
    if !metadata.is_dir {
        return Err(Error::NotDirectory {
            path: raw.to_string(),
        });
    }

    let mut entries = opened
        .handle
        .read_dir()
        .map_err(|error| Error::from_file_system(raw.to_string(), error))?
        .into_iter()
        .map(directory_entry)
        .collect::<Vec<_>>();
    sort_entries(&mut entries);

    let parent = canonical
        .parent()
        .filter(|_| root.as_ref().is_none_or(|root| canonical != root.path))
        .map(PathBuf::from);
    Ok(DirectoryListing::Directory {
        path: canonical,
        parent,
        root,
        entries,
    })
}

fn from_open_error(raw: &str, error: OpenError) -> Error {
    match error {
        OpenError::AccessDenied => Error::AccessDenied {
            path: raw.to_string(),
        },
        OpenError::FileSystem(error) => Error::from_file_system(raw.to_string(), error),
    }
}

fn requested_home(file_system: &dyn FileSystem) -> Result<(String, PathBuf), Error> {
    let path = file_system.home_dir().ok_or(Error::NoHomeDirectory)?;
    Ok((path.to_string_lossy().into_owned(), path))
}

fn directory_entry(entry: FileDirectoryEntry) -> DirectoryEntry {
    let kind = entry_kind(entry.is_symlink, entry.metadata.as_ref());
    let size = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.is_file.then_some(metadata.len));
    let modified = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.modified)
        .and_then(unix_seconds);

    DirectoryEntry {
        name: entry.name,
        kind,
        size,
        modified,
    }
}

fn entry_kind(is_symlink: bool, metadata: Option<&FileMetadata>) -> DirectoryEntryKind {
    let is_directory = metadata.is_some_and(|metadata| metadata.is_dir);
    let is_file = metadata.is_some_and(|metadata| metadata.is_file);
    match (is_symlink, is_directory, is_file) {
        (false, true, _) => DirectoryEntryKind::Directory,
        (false, _, true) => DirectoryEntryKind::File,
        (true, true, _) => DirectoryEntryKind::SymlinkDirectory,
        (true, _, true) => DirectoryEntryKind::SymlinkFile,
        _ => DirectoryEntryKind::Other,
    }
}

fn sort_entries(entries: &mut [DirectoryEntry]) {
    entries.sort_by_cached_key(|entry| {
        let is_directory = matches!(
            entry.kind,
            DirectoryEntryKind::Directory | DirectoryEntryKind::SymlinkDirectory
        );
        (!is_directory, entry.name.to_lowercase())
    });
}

fn unix_seconds(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::symlink,
        time::{Duration, UNIX_EPOCH},
    };

    use super::*;
    use crate::files::{
        list_directory,
        test_support::{ProjectClientStub, TempFileSystem, TestDatabase, project},
    };

    #[tokio::test]
    async fn no_active_profile_returns_an_empty_profile_root() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let listing = list_directory::execute(
            ListDirectory { path: None },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(listing, DirectoryListing::ProfileRoot { roots: Vec::new() });
    }

    #[tokio::test]
    async fn active_profile_without_tabs_returns_empty_roots_without_project_discovery() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::unavailable("must not be called");
        let file_system = TempFileSystem::new(home.path());

        let listing = list_directory::execute(
            ListDirectory { path: None },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(listing, DirectoryListing::ProfileRoot { roots: Vec::new() });
        assert_eq!(projects.call_count(), 0);
    }

    #[tokio::test]
    async fn profile_roots_preserve_project_identity_and_use_directory_names() {
        let home = tempfile::tempdir().unwrap();
        let work = home.path().join("work-folder");
        let personal = home.path().join("personal-folder");
        let file = home.path().join("not-a-directory");
        std::fs::create_dir(&work).unwrap();
        std::fs::create_dir(&personal).unwrap();
        std::fs::write(&file, "fixture").unwrap();

        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database
            .seed_projects(
                "phone",
                &["personal", "missing", "file", "work", "unmatched"],
            )
            .await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![
            project(&work, "work"),
            project(&file, "file"),
            project(home.path().join("missing"), "missing"),
            project(&personal, "personal"),
        ]);
        let file_system = TempFileSystem::new(home.path());

        let listing = list_directory::execute(
            ListDirectory { path: None },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(
            listing,
            DirectoryListing::ProfileRoot {
                roots: vec![
                    FileAccessRoot {
                        label: "personal-folder".into(),
                        path: personal.canonicalize().unwrap(),
                        project_session_name: SessionName::try_new("personal").unwrap(),
                    },
                    FileAccessRoot {
                        label: "work-folder".into(),
                        path: work.canonicalize().unwrap(),
                        project_session_name: SessionName::try_new("work").unwrap(),
                    },
                ],
            }
        );
    }

    #[tokio::test]
    async fn project_discovery_failure_is_distinct() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::unavailable("loom failed");
        let file_system = TempFileSystem::new(home.path());

        let error = list_directory::execute(
            ListDirectory { path: None },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert_eq!(
            error,
            Error::ProjectSourceUnavailable {
                message: "loom failed".into(),
            }
        );
    }

    #[tokio::test]
    async fn root_capability_failure_is_not_reported_as_an_empty_profile() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        std::fs::create_dir(&root).unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::with_root_error(
            home.path(),
            crate::ports::FileSystemRootError::CapabilityUnavailable {
                message: "openat2 is unavailable".into(),
            },
        );

        let error = list_directory::execute(
            ListDirectory { path: None },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert!(matches!(
            error,
            Error::ProjectSourceUnavailable { message }
                if message.contains("file access capability")
                    && message.contains("openat2 is unavailable")
        ));
    }

    #[tokio::test]
    async fn all_files_lists_home_when_confined_openat2_is_unavailable() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("zeta")).unwrap();
        std::fs::create_dir(home.path().join("alpha")).unwrap();
        std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
        std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", true).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::unavailable("must not be called");
        let file_system = TempFileSystem::with_root_error(
            home.path(),
            crate::ports::FileSystemRootError::CapabilityUnavailable {
                message: "openat2 is unavailable".into(),
            },
        );

        let listing = list_directory::execute(
            ListDirectory { path: None },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        let DirectoryListing::Directory { entries, root, .. } = listing else {
            panic!("expected directory listing");
        };
        let names = entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["alpha", "zeta", "Apple.txt", "beta.md"]);
        assert_eq!(entries[0].kind, DirectoryEntryKind::Directory);
        assert_eq!(entries[2].kind, DirectoryEntryKind::File);
        assert_eq!(root, None);
        assert_eq!(projects.call_count(), 0);
    }

    #[tokio::test]
    async fn restricted_listing_clamps_parent_at_the_project_root() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        let child = root.join("src");
        std::fs::create_dir_all(&child).unwrap();
        let root = root.canonicalize().unwrap();
        let child = child.canonicalize().unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::new(home.path());

        let root_listing = list_directory::execute(
            ListDirectory {
                path: Some(root.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();
        let child_listing = list_directory::execute(
            ListDirectory {
                path: Some(child.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert!(matches!(
            root_listing,
            DirectoryListing::Directory {
                parent: None,
                root: Some(FileAccessRoot {
                    label,
                    path,
                    project_session_name,
                }),
                ..
            } if label == "work"
                && path == root
                && project_session_name.as_ref() == "work"
        ));
        assert!(matches!(
            child_listing,
            DirectoryListing::Directory {
                parent: Some(parent),
                root: Some(FileAccessRoot {
                    label,
                    path,
                    project_session_name,
                }),
                ..
            } if parent == root
                && label == "work"
                && path == root
                && project_session_name.as_ref() == "work"
        ));
    }

    #[tokio::test]
    async fn nested_roots_use_the_most_specific_root_independent_of_tab_order() {
        let home = tempfile::tempdir().unwrap();
        let outer = home.path().join("work");
        let nested = outer.join("nested");
        let child = nested.join("src");
        std::fs::create_dir_all(&child).unwrap();
        let outer = outer.canonicalize().unwrap();
        let nested = nested.canonicalize().unwrap();
        let child = child.canonicalize().unwrap();

        for projects in [["outer", "nested"], ["nested", "outer"]] {
            let database = TestDatabase::new().await;
            database.create_profile("phone", false).await;
            database.seed_projects("phone", &projects).await;
            database.activate("phone").await;
            let projects = ProjectClientStub::with_projects(vec![
                project(&outer, "outer"),
                project(&nested, "nested"),
            ]);
            let file_system = TempFileSystem::new(home.path());

            let root_listing = list_directory::execute(
                ListDirectory {
                    path: Some(nested.to_string_lossy().into_owned()),
                },
                &database,
                &projects,
                &file_system,
            )
            .await
            .unwrap();
            let child_listing = list_directory::execute(
                ListDirectory {
                    path: Some(child.to_string_lossy().into_owned()),
                },
                &database,
                &projects,
                &file_system,
            )
            .await
            .unwrap();

            assert!(matches!(
                root_listing,
                DirectoryListing::Directory {
                    parent: None,
                    root: Some(FileAccessRoot {
                        label,
                        path,
                        project_session_name,
                    }),
                    ..
                } if label == "nested"
                    && path == nested
                    && project_session_name.as_ref() == "nested"
            ));
            assert!(matches!(
                child_listing,
                DirectoryListing::Directory {
                    parent: Some(parent),
                    root: Some(FileAccessRoot {
                        label,
                        path,
                        project_session_name,
                    }),
                    ..
                } if parent == nested
                    && label == "nested"
                    && path == nested
                    && project_session_name.as_ref() == "nested"
            ));
        }
    }

    #[tokio::test]
    async fn restricted_listing_rejects_outside_and_symlink_escape_paths() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        let outside = home.path().join("outside");
        let missing_outside = home.path().join("missing-outside");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        symlink(&outside, root.join("escape")).unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::new(home.path());

        for denied in [&outside, &missing_outside, &root.join("escape")] {
            let raw = denied.to_string_lossy().into_owned();
            let error = list_directory::execute(
                ListDirectory {
                    path: Some(raw.clone()),
                },
                &database,
                &projects,
                &file_system,
            )
            .await
            .unwrap_err();

            assert_eq!(error, Error::AccessDenied { path: raw });
        }
    }

    #[tokio::test]
    async fn restricted_listing_allows_an_in_root_symlink_target() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        let child = root.join("src");
        std::fs::create_dir_all(&child).unwrap();
        symlink(&child, root.join("src-link")).unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::new(home.path());

        let listing = list_directory::execute(
            ListDirectory {
                path: Some(root.join("src-link").to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert!(matches!(
            listing,
            DirectoryListing::Directory { path, .. } if path == child.canonicalize().unwrap()
        ));
    }

    #[tokio::test]
    async fn rejects_relative_paths() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let error = list_directory::execute(
            ListDirectory {
                path: Some("alpha".into()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert_eq!(
            error,
            Error::PathMustBeAbsolute {
                path: "alpha".into()
            }
        );
    }

    #[tokio::test]
    async fn rejects_empty_paths() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let error = list_directory::execute(
            ListDirectory {
                path: Some(String::new()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert_eq!(
            error,
            Error::PathMustBeAbsolute {
                path: String::new()
            }
        );
    }

    #[test]
    fn classifies_directory_rows_from_adapter_metadata() {
        let entry = FileDirectoryEntry {
            name: "link".into(),
            is_symlink: true,
            metadata: Some(FileMetadata {
                is_dir: true,
                is_file: false,
                len: 0,
                modified: Some(UNIX_EPOCH + Duration::from_secs(12)),
            }),
        };

        assert_eq!(
            directory_entry(entry),
            DirectoryEntry {
                name: "link".into(),
                kind: DirectoryEntryKind::SymlinkDirectory,
                size: None,
                modified: Some(12),
            }
        );
    }

    #[test]
    fn sorts_directory_rows_dirs_first_case_insensitively() {
        let mut entries = vec![
            DirectoryEntry {
                name: "beta.md".into(),
                kind: DirectoryEntryKind::File,
                size: Some(7),
                modified: None,
            },
            DirectoryEntry {
                name: "Apple".into(),
                kind: DirectoryEntryKind::Directory,
                size: None,
                modified: None,
            },
            DirectoryEntry {
                name: "alpha".into(),
                kind: DirectoryEntryKind::Directory,
                size: None,
                modified: None,
            },
        ];

        sort_entries(&mut entries);

        let names = entries
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["alpha", "Apple", "beta.md"]);
    }

    #[test]
    fn classifies_broken_symlinks_as_other() {
        assert_eq!(
            directory_entry(FileDirectoryEntry {
                name: "dangling".into(),
                is_symlink: true,
                metadata: None,
            }),
            DirectoryEntry {
                name: "dangling".into(),
                kind: DirectoryEntryKind::Other,
                size: None,
                modified: None,
            }
        );
    }
}
