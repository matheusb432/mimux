use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use mimux_models::{ProjectMuxSessionName, ProjectName};

use super::{
    absolute_path,
    profile_filter::{self, ResolvedProfileFileFilter},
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
pub struct ProfileFileFilterRoot {
    pub project_name: ProjectName,
    pub path: PathBuf,
    pub project_mux_session_name: ProjectMuxSessionName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryListing {
    ProfileFilter {
        roots: Vec<ProfileFileFilterRoot>,
    },
    Directory {
        path: PathBuf,
        parent: Option<PathBuf>,
        filter_root: Option<ProfileFileFilterRoot>,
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
            | Self::NotDirectory { path } => path,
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

    fn from_profile_filter(error: profile_filter::Error) -> Self {
        match error {
            profile_filter::Error::Database { message } => Self::Database { message },
            profile_filter::Error::ProjectSourceUnavailable { message } => {
                Self::ProjectSourceUnavailable { message }
            }
        }
    }
}

pub async fn execute(
    query: ListDirectory,
    database: &impl AppDbStore,
    projects: &impl ProjectClient,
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
    let profile_filter = profile_filter::resolve(database, projects, file_system).await;
    if let Some((raw, requested)) = requested {
        return list_path(&raw, &requested, profile_filter.as_ref().ok(), file_system);
    }

    let profile_filter = profile_filter.map_err(Error::from_profile_filter)?;
    if let Some(roots) = profile_filter.into_profile_project_roots() {
        return Ok(DirectoryListing::ProfileFilter { roots });
    }

    let (raw, requested) = requested_home(file_system)?;
    list_path(&raw, &requested, None, file_system)
}

fn list_path(
    raw: &str,
    requested: &Path,
    profile_filter: Option<&ResolvedProfileFileFilter>,
    file_system: &dyn FileSystem,
) -> Result<DirectoryListing, Error> {
    let opened = file_system
        .open(requested)
        .map_err(|error| Error::from_file_system(raw.to_string(), error))?;
    let canonical = opened.path().to_path_buf();
    let filter_root = profile_filter.and_then(|filter| filter.root_for_path(&canonical));
    let metadata = opened.metadata();
    if !metadata.is_dir {
        return Err(Error::NotDirectory {
            path: raw.to_string(),
        });
    }

    let mut entries = opened
        .read_dir()
        .map_err(|error| Error::from_file_system(raw.to_string(), error))?
        .into_iter()
        .map(directory_entry)
        .collect::<Vec<_>>();
    sort_entries(&mut entries);

    let parent = canonical
        .parent()
        .filter(|_| {
            filter_root
                .as_ref()
                .is_none_or(|filter_root| canonical != filter_root.path)
        })
        .map(PathBuf::from);
    Ok(DirectoryListing::Directory {
        path: canonical,
        parent,
        filter_root,
        entries,
    })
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

    use mimux_models::ProfileFileFilter;

    use super::*;
    use crate::files::{
        list_directory,
        test_support::{ProjectClientStub, TempFileSystem, TestDatabase, project},
    };

    #[tokio::test]
    async fn no_active_profile_lists_the_home_directory() {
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

        assert!(matches!(
            listing,
            DirectoryListing::Directory {
                path,
                filter_root: None,
                ..
            } if path == home.path().canonicalize().unwrap()
        ));
    }

    #[tokio::test]
    async fn active_profile_without_tabs_returns_empty_roots_without_project_discovery() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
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

        assert_eq!(
            listing,
            DirectoryListing::ProfileFilter { roots: Vec::new() }
        );
        assert_eq!(projects.call_count(), 0);
    }

    #[tokio::test]
    async fn profile_roots_preserve_project_identity_and_use_project_titles() {
        let home = tempfile::tempdir().unwrap();
        let work = home.path().join("work-folder");
        let personal = home.path().join("personal-folder");
        let file = home.path().join("not-a-directory");
        std::fs::create_dir(&work).unwrap();
        std::fs::create_dir(&personal).unwrap();
        std::fs::write(&file, "fixture").unwrap();

        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
        database
            .seed_projects("phone", &["PERS", "MISS", "FILE", "WORK", "NONE"])
            .await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![
            project(&work, "WORK"),
            project(&file, "FILE"),
            project(home.path().join("missing"), "MISS"),
            project(&personal, "PERS"),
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
            DirectoryListing::ProfileFilter {
                roots: vec![
                    ProfileFileFilterRoot {
                        project_name: ProjectName::try_new("pers").unwrap(),
                        path: personal.canonicalize().unwrap(),
                        project_mux_session_name: ProjectMuxSessionName::try_new("pers").unwrap(),
                    },
                    ProfileFileFilterRoot {
                        project_name: ProjectName::try_new("work").unwrap(),
                        path: work.canonicalize().unwrap(),
                        project_mux_session_name: ProjectMuxSessionName::try_new("work").unwrap(),
                    },
                ],
            }
        );
    }

    #[tokio::test]
    async fn project_discovery_failure_is_distinct() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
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
    async fn all_files_filter_lists_home_without_project_discovery() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("zeta")).unwrap();
        std::fs::create_dir(home.path().join("alpha")).unwrap();
        std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
        std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::AllFiles)
            .await;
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

        let DirectoryListing::Directory {
            entries,
            filter_root,
            ..
        } = listing
        else {
            panic!("expected directory listing");
        };
        let names = entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["alpha", "zeta", "Apple.txt", "beta.md"]);
        assert_eq!(entries[0].kind, DirectoryEntryKind::Directory);
        assert_eq!(entries[2].kind, DirectoryEntryKind::File);
        assert_eq!(filter_root, None);
        assert_eq!(projects.call_count(), 0);
    }

    #[tokio::test]
    async fn profile_filter_context_clamps_parent_at_the_project_root() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        let child = root.join("src");
        std::fs::create_dir_all(&child).unwrap();
        let root = root.canonicalize().unwrap();
        let child = child.canonicalize().unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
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
                filter_root: Some(ProfileFileFilterRoot {
                    project_name,
                    path,
                    project_mux_session_name,
                }),
                ..
            } if project_name.as_ref() == "work"
                && path == root
                && project_mux_session_name.as_ref() == "work"
        ));
        assert!(matches!(
            child_listing,
            DirectoryListing::Directory {
                parent: Some(parent),
                filter_root: Some(ProfileFileFilterRoot {
                    project_name,
                    path,
                    project_mux_session_name,
                }),
                ..
            } if parent == root
                && project_name.as_ref() == "work"
                && path == root
                && project_mux_session_name.as_ref() == "work"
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

        for projects in [["OUTR", "NEST"], ["NEST", "OUTR"]] {
            let database = TestDatabase::new().await;
            database
                .create_profile("phone", ProfileFileFilter::ProfileProjects)
                .await;
            database.seed_projects("phone", &projects).await;
            database.activate("phone").await;
            let projects = ProjectClientStub::with_projects(vec![
                project(&outer, "OUTR"),
                project(&nested, "NEST"),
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
                    filter_root: Some(ProfileFileFilterRoot {
                        project_name,
                        path,
                        project_mux_session_name,
                    }),
                    ..
                } if project_name.as_ref() == "nest"
                    && path == nested
                    && project_mux_session_name.as_ref() == "nest"
            ));
            assert!(matches!(
                child_listing,
                DirectoryListing::Directory {
                    parent: Some(parent),
                    filter_root: Some(ProfileFileFilterRoot {
                        project_name,
                        path,
                        project_mux_session_name,
                    }),
                    ..
                } if parent == nested
                    && project_name.as_ref() == "nest"
                    && path == nested
                    && project_mux_session_name.as_ref() == "nest"
            ));
        }
    }

    #[tokio::test]
    async fn explicit_listing_allows_paths_outside_the_profile_filter() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        let outside = home.path().join("outside");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        let escape = root.join("escape");
        symlink(&outside, &escape).unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::unavailable("profile filter source is unavailable");
        let file_system = TempFileSystem::new(home.path());

        for allowed in [&outside, &escape] {
            let listing = list_directory::execute(
                ListDirectory {
                    path: Some(allowed.to_string_lossy().into_owned()),
                },
                &database,
                &projects,
                &file_system,
            )
            .await
            .unwrap();

            assert!(matches!(
                listing,
                DirectoryListing::Directory {
                    path,
                    filter_root: None,
                    ..
                } if path == outside.canonicalize().unwrap()
            ));
        }
        assert_eq!(projects.call_count(), 2);
    }

    #[tokio::test]
    async fn profile_filter_context_follows_an_in_root_symlink_target() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        let child = root.join("src");
        std::fs::create_dir_all(&child).unwrap();
        symlink(&child, root.join("src-link")).unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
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
