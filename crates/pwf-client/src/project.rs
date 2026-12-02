use std::path::{Component, Path, PathBuf};

use pwf_wire::pb::{self, project_service_client::ProjectServiceClient};
pub use pwf_wire::{
    project::{ProjectLanding, ProjectLandingCommand, ProjectStatus},
    proto::project::{
        DecodeProjectLandingError, DecodeProjectStatusError, decode_project_landing,
        decode_project_status,
    },
};

/// Encodes a landing for an update request.
#[must_use]
pub fn project_landing_message(landing: ProjectLanding) -> pb::ProjectLanding {
    landing.into()
}

use pwf_wire::project::{ProjectId, ProjectIdSet};

use crate::{ClientError, PolicyChannel, RequestPolicy};

/// The projects task lists and the terminal UI cover when a command names none, which the box's
/// active mimux profile sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultProjectScope {
    /// No mimux profile is active, so task lists cover every active project.
    Unset,
    /// The active profile and the projects it shows, in its order; `None` while it shows none,
    /// when task lists cover every active project.
    Profile {
        name: String,
        projects: Option<ProjectIdSet>,
    },
}

impl DefaultProjectScope {
    #[must_use]
    pub fn projects(&self) -> Option<&ProjectIdSet> {
        match self {
            Self::Unset => None,
            Self::Profile { projects, .. } => projects.as_ref(),
        }
    }
}

impl From<pb::GetDefaultScopeResponse> for DefaultProjectScope {
    fn from(response: pb::GetDefaultScopeResponse) -> Self {
        let Some(name) = response.profile_name else {
            return Self::Unset;
        };
        let projects = ProjectIdSet::try_new(
            response
                .project_ids
                .into_iter()
                .filter_map(|id| ProjectId::try_new(id).ok()),
        )
        .ok();
        Self::Profile { name, projects }
    }
}

/// Selects the project whose task or source directory most deeply contains `directory`.
///
/// A directory inside a worktree beside its checkout also counts as its matching directory in the
/// checkout, so `<parent>/<checkout>.<branch>/<rest>` and the earlier
/// `<parent>/<checkout>.worktrees/<name>/<rest>` infer what `<parent>/<checkout>/<rest>` does when
/// a project root lies in `<parent>/<checkout>`, unless a project is registered inside that
/// worktree, which outranks any depth. Every `.` in a path component is tried as the split, and the
/// innermost candidate that maps onto a project root counts, the longest checkout name first.
///
/// Paths resolve `~` against the home directory and compare canonically when they exist. Equal
/// depths prefer a directly matching directory, then the lower project ID.
#[must_use]
pub fn project_for_directory<'projects>(
    projects: &'projects [pb::Project],
    directory: &Path,
) -> Option<&'projects pb::Project> {
    let directory = std::fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf());
    let roots = projects
        .iter()
        .flat_map(|project| {
            let source = project
                .source_value
                .as_deref()
                .filter(|_| project.source_kind.as_deref() == Some("directory"));
            [Some(project.tasks_path.as_str()), source]
                .into_iter()
                .flatten()
                .filter_map(move |raw| {
                    let path = expand_home(raw)?;
                    Some((project, std::fs::canonicalize(&path).unwrap_or(path)))
                })
        })
        .collect::<Vec<_>>();
    let worktree_location = WorktreeLocation::candidates(&directory)
        .into_iter()
        .find(|location| roots.iter().any(|(_, root)| location.maps_onto(root)));
    roots
        .into_iter()
        .filter_map(|(project, root)| {
            let is_direct = directory.starts_with(&root);
            let is_mapped = worktree_location
                .as_ref()
                .is_some_and(|location| location.checkout_directory.starts_with(&root));
            let is_inside_worktree = is_direct
                && worktree_location
                    .as_ref()
                    .is_some_and(|location| root.starts_with(&location.worktree_root));
            (is_direct || is_mapped).then_some((
                project,
                DirectoryMatch {
                    is_inside_worktree,
                    depth: root.components().count(),
                    is_direct,
                },
            ))
        })
        .max_by(|(left, left_match), (right, right_match)| {
            left_match
                .cmp(right_match)
                .then_with(|| right.id.cmp(&left.id))
        })
        .map(|(project, _)| project)
}

/// How well a project root matches a directory, best last; fields compare in this order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct DirectoryMatch {
    is_inside_worktree: bool,
    depth: usize,
    is_direct: bool,
}

const WORKTREES_DIRECTORY_SUFFIX: &str = ".worktrees";

/// Where a directory inside a worktree sits: `<checkout>.<branch>/` beside its checkout, or the
/// earlier `<checkout>.worktrees/<name>/`.
struct WorktreeLocation {
    worktree_root: PathBuf,
    checkout_root: PathBuf,
    /// The same place in `<checkout>`.
    checkout_directory: PathBuf,
}

impl WorktreeLocation {
    /// Lists the worktrees `directory` could lie in, innermost first, and within one path component
    /// the longest checkout name first.
    fn candidates(directory: &Path) -> Vec<Self> {
        let components = directory.components().collect::<Vec<_>>();
        (0..components.len())
            .rev()
            .flat_map(|index| {
                let Some(name) = components[index].as_os_str().to_str() else {
                    return Vec::new();
                };
                if let Some(checkout_name) = name
                    .strip_suffix(WORKTREES_DIRECTORY_SUFFIX)
                    .filter(|checkout_name| !checkout_name.is_empty())
                {
                    return vec![Self::mapped(&components, index, checkout_name, 2)];
                }
                name.rmatch_indices('.')
                    .map(|(dot_index, _)| &name[..dot_index])
                    .filter(|checkout_name| !checkout_name.is_empty())
                    .map(|checkout_name| Self::mapped(&components, index, checkout_name, 1))
                    .collect()
            })
            .collect()
    }

    /// Maps the worktree whose root ends `worktree_components` past `index`, where the checkout
    /// name replaces those components.
    fn mapped(
        components: &[Component<'_>],
        index: usize,
        checkout_name: &str,
        worktree_components: usize,
    ) -> Self {
        let mut checkout_root = components[..index].iter().collect::<PathBuf>();
        checkout_root.push(checkout_name);
        let mut checkout_directory = checkout_root.clone();
        checkout_directory.extend(components.iter().skip(index + worktree_components));
        Self {
            worktree_root: components
                .iter()
                .take(index + worktree_components)
                .collect(),
            checkout_root,
            checkout_directory,
        }
    }

    /// Whether `root` lies in the checkout and contains the mapped directory, so a root at an
    /// ancestor of the checkout, which matches the worktree directly, does not make every dotted
    /// directory beneath it a worktree.
    fn maps_onto(&self, root: &Path) -> bool {
        root.starts_with(&self.checkout_root) && self.checkout_directory.starts_with(root)
    }
}

/// Resolves a stored project path, expanding a leading `~` against the home directory.
#[must_use]
pub fn expand_home(raw: &str) -> Option<PathBuf> {
    if raw == "~" {
        std::env::home_dir()
    } else if let Some(tail) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        Some(std::env::home_dir()?.join(tail))
    } else {
        Some(PathBuf::from(raw))
    }
}

#[derive(Clone)]
pub struct ProjectClient {
    channel: tonic::transport::Channel,
    request_policy: RequestPolicy,
}

impl ProjectClient {
    pub(crate) fn new(channel: tonic::transport::Channel, request_policy: RequestPolicy) -> Self {
        Self {
            channel,
            request_policy,
        }
    }

    pub async fn add_vault_project(
        &self,
        request: pb::AddVaultProjectRequest,
    ) -> Result<pb::AddVaultProjectResponse, ClientError> {
        self.client()
            .add_vault_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn add_project(
        &self,
        request: pb::AddProjectRequest,
    ) -> Result<pb::AddProjectResponse, ClientError> {
        self.client()
            .add_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn get_default_scope(&self) -> Result<DefaultProjectScope, ClientError> {
        self.client()
            .get_default_scope(pb::GetDefaultScopeRequest {})
            .await
            .map(|response| response.into_inner().into())
            .map_err(Into::into)
    }

    pub async fn get_project(
        &self,
        request: pb::GetProjectRequest,
    ) -> Result<pb::GetProjectResponse, ClientError> {
        self.client()
            .get_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn list_projects(
        &self,
        request: pb::ListProjectsRequest,
    ) -> Result<pb::ListProjectsResponse, ClientError> {
        self.client()
            .list_projects(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn delete_project(
        &self,
        request: pb::DeleteProjectRequest,
    ) -> Result<pb::DeleteProjectResponse, ClientError> {
        self.client()
            .delete_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn pause_project(
        &self,
        request: pb::PauseProjectRequest,
    ) -> Result<pb::PauseProjectResponse, ClientError> {
        self.client()
            .pause_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn rename_project(
        &self,
        request: pb::RenameProjectRequest,
    ) -> Result<pb::RenameProjectResponse, ClientError> {
        self.client()
            .rename_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn resume_project(
        &self,
        request: pb::ResumeProjectRequest,
    ) -> Result<pb::ResumeProjectResponse, ClientError> {
        self.client()
            .resume_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn update_project(
        &self,
        request: pb::UpdateProjectRequest,
    ) -> Result<pb::UpdateProjectResponse, ClientError> {
        self.client()
            .update_project(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    fn client(&self) -> ProjectServiceClient<PolicyChannel> {
        ProjectServiceClient::with_interceptor(
            crate::release::ReleaseChannel(self.channel.clone()),
            self.request_policy.clone(),
        )
        .max_encoding_message_size(super::MAX_REQUEST_MESSAGE_SIZE)
        .max_decoding_message_size(super::MAX_RESPONSE_MESSAGE_SIZE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory_project(id: &str, source: &Path, tasks: &Path) -> pb::Project {
        pb::Project {
            id: id.to_string(),
            source_kind: Some("directory".to_string()),
            source_value: Some(source.to_string_lossy().into_owned()),
            tasks_path: tasks.to_string_lossy().into_owned(),
            ..Default::default()
        }
    }

    fn inferred<'projects>(
        projects: &'projects [pb::Project],
        directory: &Path,
    ) -> Option<&'projects str> {
        project_for_directory(projects, directory).map(|project| project.id.as_str())
    }

    #[test]
    fn worktrees_beside_a_source_belong_to_its_project() {
        let projects = [directory_project(
            "APP",
            Path::new("/src/app"),
            Path::new("/notes/app"),
        )];
        for directory in [
            "/src/app/crates",
            "/src/app.app7",
            "/src/app.app7/crates",
            "/src/app.app7-pwf154/crates",
            "/src/app.feat-login",
            "/src/app.feat-login/crates",
            "/src/app.release.1.2/crates",
            "/src/app.bak",
            "/src/app.worktrees",
            "/src/app.worktrees/app7",
            "/src/app.worktrees/app7/crates",
            "/notes/app",
        ] {
            assert_eq!(
                inferred(&projects, Path::new(directory)),
                Some("APP"),
                "{directory}"
            );
        }
        for directory in [
            "/src/application",
            "/src/application.worktrees/app7",
            "/src/application.app7",
            "/src/other.feat-login",
            "/src/.app7",
            "/src/app-feat",
        ] {
            assert_eq!(
                inferred(&projects, Path::new(directory)),
                None,
                "{directory}"
            );
        }
    }

    #[test]
    fn a_dotted_sibling_registered_as_a_project_resolves_to_itself() {
        let projects = [
            directory_project("FOO", Path::new("/src/foo"), Path::new("/notes/foo")),
            directory_project("BAR", Path::new("/src/foo.bar"), Path::new("/notes/bar")),
        ];
        for (directory, expected) in [
            ("/src/foo/crates", "FOO"),
            ("/src/foo.feat", "FOO"),
            ("/src/foo.bar", "BAR"),
            ("/src/foo.bar/crates", "BAR"),
            ("/src/foo.bar.feat/crates", "BAR"),
        ] {
            assert_eq!(
                inferred(&projects, Path::new(directory)),
                Some(expected),
                "{directory}"
            );
        }
    }

    #[test]
    fn a_nested_source_is_found_at_its_directory_inside_a_real_worktree() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let checkout = root_path.join("mono");
        let source = checkout.join("packages/app");
        let sibling = checkout.join("packages/lib");
        let worktree = root_path.join("mono.worktrees/app7");
        let tasks = root_path.join("notes");
        for directory in [
            &source,
            &sibling,
            &worktree.join("packages/app/src"),
            &tasks,
        ] {
            std::fs::create_dir_all(directory).unwrap();
        }
        let projects = [
            directory_project("APP", &source, &tasks.join("app")),
            directory_project("LIB", &sibling, &tasks.join("lib")),
            directory_project("ALL", &root_path, &tasks.join("all")),
        ];

        assert_eq!(
            inferred(&projects, &worktree.join("packages/app/src")),
            Some("APP"),
            "the deepest matching source outranks one that contains the worktree"
        );
        assert_eq!(
            inferred(&projects, &worktree),
            Some("ALL"),
            "the worktree root infers what the checkout root does"
        );
    }

    #[test]
    fn a_project_registered_inside_a_worktree_outranks_the_checkout_it_maps_to() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let checkout = root_path.join("app");
        let worktree = root_path.join("app.worktrees/app7");
        std::fs::create_dir_all(&checkout).unwrap();
        std::fs::create_dir_all(&worktree).unwrap();
        let projects = [
            directory_project("APP", &checkout, &root_path.join("notes/app")),
            directory_project("WORK", &worktree, &root_path.join("notes/work")),
        ];

        assert_eq!(inferred(&projects, &worktree), Some("WORK"));
    }

    #[test]
    fn a_project_registered_inside_a_worktree_outranks_a_deeper_mapped_source() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let source = root_path.join("mono/a/b");
        let worktree = root_path.join("mono.worktrees/n");
        let directory = worktree.join("a/b");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        let projects = [
            directory_project("APP", &source, &root_path.join("notes/app")),
            directory_project("WORK", &worktree, &root_path.join("notes/work")),
        ];

        assert_eq!(inferred(&projects, &directory), Some("WORK"));
    }

    #[test]
    fn worktree_candidates_run_from_the_innermost_outward() {
        let roots = |directory: &str| {
            WorktreeLocation::candidates(Path::new(directory))
                .into_iter()
                .map(|location| (location.worktree_root, location.checkout_directory))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            roots("/a/x.worktrees/one/y.ab1/rest"),
            [
                (
                    PathBuf::from("/a/x.worktrees/one/y.ab1"),
                    PathBuf::from("/a/x.worktrees/one/y/rest")
                ),
                (
                    PathBuf::from("/a/x.worktrees/one"),
                    PathBuf::from("/a/x/y.ab1/rest")
                ),
            ]
        );
        assert_eq!(
            roots("/a/x.y.z"),
            [
                (PathBuf::from("/a/x.y.z"), PathBuf::from("/a/x.y")),
                (PathBuf::from("/a/x.y.z"), PathBuf::from("/a/x")),
            ]
        );
        assert_eq!(roots("/a/.worktrees/one"), Vec::<(PathBuf, PathBuf)>::new());
        assert_eq!(roots("/a/.ab1/b"), Vec::<(PathBuf, PathBuf)>::new());
        assert_eq!(roots("/a/b"), Vec::<(PathBuf, PathBuf)>::new());
    }

    #[test]
    fn an_outer_worktree_counts_when_the_innermost_maps_onto_no_project() {
        let projects = [
            directory_project("APP", Path::new("/src/app"), Path::new("/notes/app")),
            directory_project("ALL", Path::new("/"), Path::new("/notes/all")),
        ];
        for directory in [
            "/src/app.app7/vendor/lib.ab2/src",
            "/src/app.feat-login/vendor/lib.v2/src",
        ] {
            assert_eq!(
                inferred(&projects, Path::new(directory)),
                Some("APP"),
                "{directory}"
            );
        }
    }
}
