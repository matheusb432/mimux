//! Infers the managed project that owns an editor context path.

use std::path::PathBuf;

use pwf_client::{ClientError, pb, project::ProjectClient};

pub(crate) async fn active_projects(
    projects: &ProjectClient,
) -> Result<Vec<pb::Project>, ClientError> {
    let mut response = projects
        .list_projects(pb::ListProjectsRequest {
            status: pb::ProjectStatusFilter::ActiveOnly as i32,
        })
        .await?;
    response
        .projects
        .sort_by(|left, right| left.id.cmp(&right.id));
    Ok(response.projects)
}

/// Checks context paths in priority order, selecting each one's project as
/// [`pwf_client::project::project_for_directory`] does; a file, after resolving symlinks, counts as
/// its directory.
pub(crate) fn infer_from_projects(
    projects: &[pb::Project],
    context_paths: &[PathBuf],
) -> Option<String> {
    context_paths.iter().find_map(|path| {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        let directory = if path.is_dir() {
            path.as_path()
        } else {
            path.parent().unwrap_or(&path)
        };
        pwf_client::project::project_for_directory(projects, directory)
            .map(|project| project.id.clone())
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn project(id: &str, tasks_path: &Path, source_path: Option<&Path>) -> pb::Project {
        pb::Project {
            id: id.to_string(),
            tasks_path: tasks_path.to_str().unwrap().to_string(),
            source_kind: source_path.map(|_| "directory".to_string()),
            source_value: source_path.map(|path| path.to_str().unwrap().to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn earlier_context_path_wins_over_the_working_directory() {
        let projects = [
            project("NOTE", Path::new("/vault/notes"), None),
            project(
                "CODE",
                Path::new("/vault/code-tasks"),
                Some(Path::new("/src/code")),
            ),
        ];

        let project = infer_from_projects(
            &projects,
            &[
                PathBuf::from("/vault/notes/NOTE-0001.md"),
                PathBuf::from("/src/code/crates"),
            ],
        );

        assert_eq!(project.as_deref(), Some("NOTE"));
    }

    #[test]
    fn a_file_or_directory_inside_a_worktree_beside_the_checkout_finds_its_project() {
        let projects = [project(
            "CODE",
            Path::new("/vault/code-tasks"),
            Some(Path::new("/src/code")),
        )];

        for context in [
            "/src/code.feature/crates/lib.rs",
            "/src/code.feature/crates",
        ] {
            assert_eq!(
                infer_from_projects(&projects, &[PathBuf::from(context)]).as_deref(),
                Some("CODE"),
                "{context}"
            );
        }
        assert_eq!(
            infer_from_projects(&projects, &[PathBuf::from("/src/other/lib.rs")]),
            None
        );
    }
}
