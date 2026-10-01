use std::path::{Component, Path};

use leptos::prelude::*;
use mimux_models::{ProjectId, host_path};
use thiserror::Error;

use super::api::{get_profile_file_scope::ProfileFileRoot, list_directory::DirectoryTarget};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum FilesRoute {
    Root,
    Directory(FilesDirectory),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FilesDirectory {
    path: String,
    project: Option<(ProjectId, String)>,
    uploads: bool,
}

#[derive(Debug, Error)]
#[error("invalid Files directory route")]
pub(crate) struct InvalidFilesDirectory;

impl FilesDirectory {
    pub(crate) fn try_new(
        path: String,
        project: Option<(ProjectId, String)>,
    ) -> Result<Self, InvalidFilesDirectory> {
        if !absolute_path(&path)
            || project.as_ref().is_some_and(|(_, root)| {
                !absolute_path(root) || !Path::new(&path).starts_with(root)
            })
        {
            return Err(InvalidFilesDirectory);
        }
        Ok(Self {
            path,
            project,
            uploads: false,
        })
    }

    pub(crate) fn try_uploads(
        path: String,
        project: (ProjectId, String),
    ) -> Result<Self, InvalidFilesDirectory> {
        let mut directory = Self::try_new(path, Some(project))?;
        directory.uploads = true;
        Ok(directory)
    }

    pub(crate) const fn is_uploads(&self) -> bool {
        self.uploads
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn project(&self) -> Option<(&ProjectId, &str)> {
        self.project.as_ref().map(|(id, root)| (id, root.as_str()))
    }

    pub(super) fn title(&self) -> &str {
        self.project()
            .map_or(self.path(), |(_, root)| root)
            .rsplit('/')
            .find(|segment| !segment.is_empty())
            .unwrap_or("/")
    }

    pub(super) fn project_root(&self) -> Option<ProfileFileRoot> {
        self.project
            .as_ref()
            .map(|(project_id, path)| ProfileFileRoot {
                project_id: project_id.clone(),
                path: path.clone(),
            })
    }

    fn target(&self) -> DirectoryTarget {
        if self.uploads
            && let Some((project_id, _)) = &self.project
        {
            return DirectoryTarget::ProjectUploads {
                project_id: project_id.clone(),
                path: self.path.clone(),
            };
        }
        self.project.as_ref().map_or_else(
            || DirectoryTarget::AbsolutePath(self.path.clone()),
            |(project_id, _)| DirectoryTarget::Project {
                project_id: project_id.clone(),
                path: self.path.clone(),
            },
        )
    }
}

fn absolute_path(path: &str) -> bool {
    host_path::is_absolute(path)
        && !path.contains('\0')
        && !Path::new(path)
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
}

#[derive(Clone, Copy)]
pub(crate) struct FilesRouteContext {
    pub(crate) current: Signal<Option<FilesRoute>>,
    pub(crate) navigate: Callback<FilesRoute>,
}

impl FilesRouteContext {
    pub(super) fn current_directory(self) -> Signal<Option<DirectoryTarget>> {
        Signal::derive(move || match self.current.get() {
            Some(FilesRoute::Root) | None => None,
            Some(FilesRoute::Directory(directory)) => Some(directory.target()),
        })
    }

    pub(super) fn open_directory(self, path: String, root: Option<ProfileFileRoot>) {
        let uploads = self.current.get_untracked().is_some_and(|route| matches!(route, FilesRoute::Directory(directory) if directory.is_uploads() && root.as_ref().is_some_and(|root| directory.project() == Some((&root.project_id, root.path.as_str())))));
        let project = root.map(|root| (root.project_id, root.path));
        let directory = match (uploads, project) {
            (true, Some(project)) => FilesDirectory::try_uploads(path, project),
            (_, project) => FilesDirectory::try_new(path, project),
        };
        match directory {
            Ok(directory) => self.navigate.run(FilesRoute::Directory(directory)),
            Err(error) => {
                crate::shared::error::log_error("opening a directory route failed", error);
            }
        }
    }
}
