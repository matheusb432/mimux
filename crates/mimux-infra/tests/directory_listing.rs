#![cfg(test)]

#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use mimux_application::{
    files::list_directory::{self, *},
    ports::{
        FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemProbe, OpenedPath,
        ProjectFileVisibility,
    },
    projects::create_project,
};
use mimux_infra::{app_db::SqliteAppDb, db, fs::LocalFileSystem};
use mimux_models::{
    NewProject, Project, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectStatus,
};

struct TestDatabase {
    db: SqliteAppDb,
    _directory: tempfile::TempDir,
}
impl TestDatabase {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let pool = db::build_runtime_pool(&db::database_path_in(directory.path()))
            .await
            .unwrap();
        Self {
            db: SqliteAppDb::new(pool),
            _directory: directory,
        }
    }
    async fn store_projects(&self, projects: &[Project]) {
        for project in projects {
            create_project::execute(
                create_project::CreateProject {
                    profile_id: None,
                    project: NewProject {
                        quick_read_mode: project.quick_read_mode(),
                        id: project.id().clone(),
                        display_name: project.display_name().clone(),
                        directory: project.path().clone(),
                        mux_session_name: project.mux_session_name().clone(),
                        color: project.configured_color(),
                        viewable_extensions: project.viewable_extensions().clone(),
                        file_ignore_mode: project.file_ignore_mode(),
                        upload_directory: project.upload_directory().clone(),
                        terminal_layout: project.terminal_layout(),
                        push_notifications: project.push_notifications(),
                        git_remote: project.git_remote().cloned(),
                        affiliation: project.affiliation(),
                        groups: project.groups().clone(),
                        include_in_full_export: project.include_in_full_export(),
                        build_delivery: project.build_delivery(),
                    },
                },
                &self.db,
            )
            .await
            .unwrap();
        }
    }
}

struct TempFileSystem {
    home: PathBuf,
}
impl TempFileSystem {
    fn new(path: &Path) -> Self {
        Self {
            home: path.to_owned(),
        }
    }
}
impl FileSystemProbe for TempFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }
    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        LocalFileSystem.metadata(path)
    }
}
impl FileSystem for TempFileSystem {
    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        LocalFileSystem.open(path)
    }
}

struct PassThroughVisibility;

impl ProjectFileVisibility for PassThroughVisibility {
    fn visible_entries(
        &self,
        _project_id: &ProjectId,
        _configured_root: &Path,
        _directory: &Path,
        _mode: ProjectFileIgnoreMode,
        entries: Vec<FileDirectoryEntry>,
    ) -> Vec<FileDirectoryEntry> {
        entries
    }
}

async fn list(
    query: DirectoryTarget,
    file_system: &dyn FileSystem,
) -> Result<DirectoryListing, ListDirectoryError> {
    let database = TestDatabase::new().await;
    list_directory::execute(
        ListDirectory {
            show_hidden_files: false,
            target: query,
            page: DirectoryPage::default(),
        },
        file_system,
        &PassThroughVisibility,
        &database.db,
    )
    .await
}

#[tokio::test]
async fn pages_have_a_total_order_and_continue_after_a_removed_entry() {
    let home = tempfile::tempdir().unwrap();
    for name in ["zeta", "alpha"] {
        std::fs::create_dir(home.path().join(name)).unwrap();
    }
    std::fs::write(home.path().join("apple"), "").unwrap();
    let case_sensitive = !home.path().join("Apple").exists();
    let file_names: &[&str] = if case_sensitive {
        &["Apple", "beta"]
    } else {
        &["beta"]
    };
    for name in file_names {
        std::fs::write(home.path().join(name), "").unwrap();
    }
    let file_system = TempFileSystem::new(home.path());
    let database = TestDatabase::new().await;
    let first = list_directory::execute(
        ListDirectory {
            show_hidden_files: false,
            target: DirectoryTarget::Home,
            page: DirectoryPage::try_new(2, None).unwrap(),
        },
        &file_system,
        &PassThroughVisibility,
        &database.db,
    )
    .await
    .unwrap();
    let mut token = first.next_page_token;
    let mut names = first
        .entries
        .into_iter()
        .map(|entry| entry.name)
        .collect::<Vec<_>>();
    std::fs::remove_dir(home.path().join("zeta")).unwrap();
    for _ in 0..2 {
        let Some(page_token) = token.take() else {
            break;
        };
        let listing = list_directory::execute(
            ListDirectory {
                show_hidden_files: false,
                target: DirectoryTarget::Home,
                page: DirectoryPage::try_new(2, Some(&page_token)).unwrap(),
            },
            &file_system,
            &PassThroughVisibility,
            &database.db,
        )
        .await
        .unwrap();
        names.extend(listing.entries.into_iter().map(|entry| entry.name));
        token = listing.next_page_token;
    }
    let expected: &[&str] = if case_sensitive {
        &["alpha", "zeta", "Apple", "apple", "beta"]
    } else {
        &["alpha", "zeta", "apple", "beta"]
    };
    assert_eq!(names, expected);
    assert!(token.is_none());
}

#[tokio::test]
async fn continuation_tracks_entries_added_or_removed_around_an_absent_cursor() {
    let home = tempfile::tempdir().unwrap();
    for name in ["bravo", "delta"] {
        std::fs::write(home.path().join(name), "").unwrap();
    }
    let file_system = TempFileSystem::new(home.path());
    let database = TestDatabase::new().await;
    let query = |token: Option<&str>| ListDirectory {
        show_hidden_files: false,
        target: DirectoryTarget::Home,
        page: DirectoryPage::try_new(1, token).unwrap(),
    };
    let first = list_directory::execute(
        query(None),
        &file_system,
        &PassThroughVisibility,
        &database.db,
    )
    .await
    .unwrap();
    assert_eq!(first.entries[0].name, "bravo");
    let token = first.next_page_token.unwrap();
    for name in ["bravo", "delta"] {
        std::fs::remove_file(home.path().join(name)).unwrap();
    }
    std::fs::write(home.path().join("alpha"), "").unwrap();
    let empty = list_directory::execute(
        query(Some(&token)),
        &file_system,
        &PassThroughVisibility,
        &database.db,
    )
    .await
    .unwrap();
    assert_eq!(empty.entries, []);
    assert!(empty.next_page_token.is_none());

    std::fs::write(home.path().join("charlie"), "").unwrap();
    let added = list_directory::execute(
        query(Some(&token)),
        &file_system,
        &PassThroughVisibility,
        &database.db,
    )
    .await
    .unwrap();
    assert_eq!(added.entries.len(), 1);
    assert_eq!(added.entries[0].name, "charlie");
    assert!(added.next_page_token.is_none());
}

#[tokio::test]
async fn continuation_tokens_cannot_be_reused_for_another_directory() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("child")).unwrap();
    std::fs::write(home.path().join("file"), "").unwrap();
    let file_system = TempFileSystem::new(home.path());
    let database = TestDatabase::new().await;
    let first = list_directory::execute(
        ListDirectory {
            show_hidden_files: false,
            target: DirectoryTarget::Home,
            page: DirectoryPage::try_new(1, None).unwrap(),
        },
        &file_system,
        &PassThroughVisibility,
        &database.db,
    )
    .await
    .unwrap();
    let result = list_directory::execute(
        ListDirectory {
            show_hidden_files: false,
            target: DirectoryTarget::AbsolutePath(
                AbsoluteDirectoryPath::try_new(
                    home.path().join("child").to_string_lossy().into_owned(),
                )
                .unwrap(),
            ),
            page: DirectoryPage::try_new(1, first.next_page_token.as_deref()).unwrap(),
        },
        &file_system,
        &PassThroughVisibility,
        &database.db,
    )
    .await;
    assert!(matches!(result, Err(ListDirectoryError::InvalidPageToken)));
}

#[tokio::test]
async fn lists_home_and_sorts_directories_before_files() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("zeta")).unwrap();
    std::fs::create_dir(home.path().join("alpha")).unwrap();
    std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
    std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
    let file_system = TempFileSystem::new(home.path());

    let listing = list(DirectoryTarget::Home, &file_system).await.unwrap();

    assert_eq!(listing.path, dunce::canonicalize(home.path()).unwrap());
    assert_eq!(
        listing.parent,
        dunce::canonicalize(home.path())
            .unwrap()
            .parent()
            .map(PathBuf::from)
    );
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "zeta", "Apple.txt", "beta.md"]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn canonicalizes_an_absolute_symlink_path() {
    let home = tempfile::tempdir().unwrap();
    let directory = home.path().join("directory");
    std::fs::create_dir(&directory).unwrap();
    let link = home.path().join("link");
    symlink(&directory, &link).unwrap();
    let file_system = TempFileSystem::new(home.path());

    let listing = list(
        DirectoryTarget::AbsolutePath(
            AbsoluteDirectoryPath::try_new(link.to_string_lossy().into_owned()).unwrap(),
        ),
        &file_system,
    )
    .await
    .unwrap();

    assert_eq!(listing.path, directory.canonicalize().unwrap());
    assert_eq!(
        listing.parent,
        directory
            .canonicalize()
            .unwrap()
            .parent()
            .map(PathBuf::from)
    );
}

struct IgnoreNamedEntry;

impl ProjectFileVisibility for IgnoreNamedEntry {
    fn visible_entries(
        &self,
        project_id: &ProjectId,
        configured_root: &Path,
        directory: &Path,
        mode: ProjectFileIgnoreMode,
        entries: Vec<FileDirectoryEntry>,
    ) -> Vec<FileDirectoryEntry> {
        assert_eq!(project_id.as_ref(), "MUX");
        assert_eq!(configured_root, directory);
        assert_eq!(mode, ProjectFileIgnoreMode::GitIgnore);
        entries
            .into_iter()
            .filter(|entry| entry.name != "ignored")
            .collect()
    }
}

#[tokio::test]
async fn project_listing_uses_its_persisted_file_visibility_setting() {
    let project_root = tempfile::tempdir().unwrap();
    std::fs::write(project_root.path().join("ignored"), "fixture\n").unwrap();
    std::fs::write(project_root.path().join("visible"), "fixture\n").unwrap();
    let file_system = TempFileSystem::new(project_root.path());
    let database = TestDatabase::new().await;
    let project = Project::new(
        ProjectId::try_new("MUX".to_owned()).unwrap(),
        ProjectName::try_new("Mimux".to_owned()).unwrap(),
        ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
        ProjectPath::try_new(project_root.path().to_path_buf()).unwrap(),
        None,
        ProjectStatus::Active,
    );
    database.store_projects(&[project]).await;

    let listing = list_directory::execute(
        ListDirectory {
            show_hidden_files: false,
            target: DirectoryTarget::Project {
                project_id: ProjectId::try_new("MUX".to_owned()).unwrap(),
                path: AbsoluteDirectoryPath::try_new(
                    project_root.path().to_string_lossy().into_owned(),
                )
                .unwrap(),
            },
            page: DirectoryPage::default(),
        },
        &file_system,
        &IgnoreNamedEntry,
        &database.db,
    )
    .await
    .unwrap();

    assert_eq!(
        listing
            .entries
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>(),
        ["visible"]
    );
}
