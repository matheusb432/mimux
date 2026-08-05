use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use super::list_directory::FileAccessRoot;
use crate::ports::{
    AppDbStore, FileSystem, FileSystemError, FileSystemRoot, FileSystemRootError, OpenedPath,
    ProjectClient, ProjectClientError,
};

pub(super) enum FileAccess {
    AllFiles,
    Profile { roots: Vec<ProfileRoot> },
}

#[derive(Clone)]
pub(super) struct ProfileRoot {
    listing: FileAccessRoot,
    handle: Arc<dyn FileSystemRoot>,
}

pub(super) enum AuthorizedPath {
    AllFiles,
    Profile(FileAccessRoot),
}

pub(super) struct OpenedAuthorizedPath {
    pub(super) authorization: AuthorizedPath,
    pub(super) handle: Box<dyn OpenedPath>,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum OpenError {
    #[error("access denied")]
    AccessDenied,
    #[error(transparent)]
    FileSystem(#[from] FileSystemError),
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("database failure: {message}")]
    Database { message: String },
    #[error("project source is unavailable: {message}")]
    ProjectSourceUnavailable { message: String },
    #[error("file access capability is unavailable: {message}")]
    FileAccessUnavailable { message: String },
}

impl FileAccess {
    pub(super) fn roots(&self) -> Option<Vec<FileAccessRoot>> {
        match self {
            Self::AllFiles => None,
            Self::Profile { roots } => {
                Some(roots.iter().map(|root| root.listing.clone()).collect())
            }
        }
    }

    pub(super) fn open(
        &self,
        requested: &Path,
        file_system: &dyn FileSystem,
    ) -> Result<OpenedAuthorizedPath, OpenError> {
        match self {
            Self::AllFiles => Ok(OpenedAuthorizedPath {
                authorization: AuthorizedPath::AllFiles,
                handle: file_system.open(requested)?,
            }),
            Self::Profile { roots } => open_profile_path(roots, requested),
        }
    }
}

fn open_profile_path(
    roots: &[ProfileRoot],
    requested: &Path,
) -> Result<OpenedAuthorizedPath, OpenError> {
    let lexical = lexical_normalize(requested);
    let initial_root = most_specific_root(roots, &lexical).ok_or(OpenError::AccessDenied)?;
    let relative = lexical
        .strip_prefix(&initial_root.listing.path)
        .map_err(|_| OpenError::AccessDenied)?;
    let initially_opened = initial_root.handle.open(relative)?;
    let canonical = initially_opened.path();
    let authorized_root = most_specific_root(roots, canonical).ok_or(OpenError::AccessDenied)?;
    let handle = if authorized_root.listing.path == initial_root.listing.path {
        initially_opened
    } else {
        let relative = canonical
            .strip_prefix(&authorized_root.listing.path)
            .map_err(|_| OpenError::AccessDenied)?;
        authorized_root.handle.open(relative)?
    };

    Ok(OpenedAuthorizedPath {
        authorization: AuthorizedPath::Profile(authorized_root.listing.clone()),
        handle,
    })
}

fn most_specific_root<'a>(roots: &'a [ProfileRoot], path: &Path) -> Option<&'a ProfileRoot> {
    roots
        .iter()
        .filter(|root| path.starts_with(&root.listing.path))
        .max_by_key(|root| root.listing.path.components().count())
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

pub(super) async fn resolve(
    database: &impl AppDbStore,
    projects: &dyn ProjectClient,
    file_system: &dyn FileSystem,
) -> Result<FileAccess, Error> {
    let mut transaction = database
        .pool()
        .begin()
        .await
        .map_err(|error| Error::Database {
            message: error.to_string(),
        })?;
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.all_files_enabled AS "all_files_enabled: bool",
            profile_project.project_session_name AS "project_session_name?"
        FROM profile_state
        JOIN profile
          ON profile.profile_id = profile_state.active_profile_id
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
        WHERE profile_state.profile_state_id = 1
        ORDER BY profile_project.position
        "#,
    )
    .fetch_all(&mut *transaction)
    .await
    .map_err(|error| Error::Database {
        message: error.to_string(),
    })?;
    transaction
        .commit()
        .await
        .map_err(|error| Error::Database {
            message: format!("committing file access read transaction: {error}"),
        })?;

    let Some(first) = rows.first() else {
        return Ok(FileAccess::Profile { roots: Vec::new() });
    };
    if first.all_files_enabled {
        return Ok(FileAccess::AllFiles);
    }

    let project_session_names = rows
        .into_iter()
        .filter_map(|row| row.project_session_name)
        .collect::<Vec<_>>();
    if project_session_names.is_empty() {
        return Ok(FileAccess::Profile { roots: Vec::new() });
    }
    let projects = projects
        .list_projects()
        .map_err(project_source_unavailable)?;
    let mut roots = Vec::new();
    for project_session_name in project_session_names {
        let Some(project) = projects
            .iter()
            .find(|project| project.session_name().as_ref() == project_session_name)
        else {
            continue;
        };
        match file_system.open_root(project.path()) {
            Ok(handle) => {
                let path = handle.path().to_path_buf();
                let label = path.file_name().map_or_else(
                    || path.to_string_lossy().into_owned(),
                    |name| name.to_string_lossy().into_owned(),
                );
                roots.push(ProfileRoot {
                    listing: FileAccessRoot {
                        label,
                        path,
                        project_session_name: project.session_name().clone(),
                    },
                    handle,
                });
            }
            Err(FileSystemRootError::Unusable(_)) => {}
            Err(FileSystemRootError::CapabilityUnavailable { message }) => {
                return Err(Error::FileAccessUnavailable { message });
            }
        }
    }

    Ok(FileAccess::Profile { roots })
}

fn project_source_unavailable(error: ProjectClientError) -> Error {
    let message = match error {
        ProjectClientError::Unavailable { message }
        | ProjectClientError::InvalidData { message } => message,
    };
    Error::ProjectSourceUnavailable { message }
}
