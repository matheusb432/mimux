use std::fmt::Write as _;

use pwf_client::{PwfClient, pb, project::ProjectStatus};
use pwf_models::project::ProjectId;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::ToolError;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Project ID or name; omit to list every project.
    id: Option<String>,
}

pub(crate) async fn execute(
    client: &PwfClient,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let Some(id) = parameters.id else {
        let projects = client
            .project()
            .list_projects(pb::ListProjectsRequest {
                status: pb::ProjectStatusFilter::IncludingPaused as i32,
            })
            .await?
            .projects;
        return render_projects(&projects);
    };
    let project = select(client, id).await?;
    let notes = client
        .note()
        .list_notes(pb::ListNotesRequest {
            project_id: project.id.clone(),
            limit_kind: pb::NoteListLimitKind::Unlimited as i32,
            limit: 0,
        })
        .await?;
    let groups = client
        .task()
        .list_task_groups(pb::ListTaskGroupsRequest {
            project_id: project.id.clone(),
        })
        .await?;
    let mut output = render_project(&project, &notes.notes)?;
    render_groups(&groups.groups, &mut output);
    Ok(output)
}

/// One line per group in tree order with its active and backlogged task count.
fn render_groups(groups: &[pb::TaskGroup], output: &mut String) {
    for group in groups {
        let _ = writeln!(
            output,
            "group {} ({} open)",
            group.path, group.open_member_count
        );
    }
}

/// Uses the supplied project, else the registered project containing the working directory.
pub(crate) async fn resolve(
    client: &PwfClient,
    supplied: Option<&str>,
    directory: Option<&std::path::Path>,
) -> Result<Option<ProjectId>, ToolError> {
    if let Some(supplied) = supplied {
        let project = select(client, supplied.to_string()).await?;
        return project
            .id
            .parse()
            .map(Some)
            .map_err(|_| ToolError::UnexpectedResponse("invalid project ID"));
    }
    let Some(directory) = directory else {
        return Ok(None);
    };
    let projects = client
        .project()
        .list_projects(pb::ListProjectsRequest {
            status: pb::ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?
        .projects;
    Ok(
        pwf_client::project::project_for_directory(&projects, directory)
            .and_then(|project| project.id.parse().ok()),
    )
}

/// Like [`resolve`], but a project is mandatory.
pub(crate) async fn require(
    client: &PwfClient,
    supplied: Option<&str>,
    directory: Option<&std::path::Path>,
) -> Result<ProjectId, ToolError> {
    resolve(client, supplied, directory).await?.ok_or_else(|| {
        ToolError::InvalidInput(
            "project is required outside a registered project directory".to_string(),
        )
    })
}

/// Reads the project with this ID or name, paused or not.
async fn select(client: &PwfClient, project: String) -> Result<pb::GetProjectResponse, ToolError> {
    Ok(client
        .project()
        .get_project(pb::GetProjectRequest {
            project,
            status: pb::ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?)
}

/// `[paused] ` or `[unmanaged] ` for a project that is not active, else nothing.
fn status_marker(status: i32) -> Result<&'static str, ToolError> {
    match pwf_client::project::decode_project_status(status) {
        Ok(ProjectStatus::Active) => Ok(""),
        Ok(ProjectStatus::Paused) => Ok("[paused] "),
        Ok(ProjectStatus::Unmanaged) => Ok("[unmanaged] "),
        Err(_) => Err(ToolError::UnexpectedResponse("invalid project status")),
    }
}

fn render_projects(projects: &[pb::Project]) -> Result<String, ToolError> {
    let mut output = String::new();
    for project in projects {
        let _ = writeln!(
            output,
            "{} {}{}",
            project.id,
            status_marker(project.status)?,
            project.title
        );
    }
    if output.is_empty() {
        output.push_str("no projects\n");
    }
    Ok(output)
}

fn render_project(
    project: &pb::GetProjectResponse,
    notes: &[pb::ListedNote],
) -> Result<String, ToolError> {
    let mut output = format!(
        "{} {}{}\n",
        project.id,
        status_marker(project.status)?,
        project.title
    );
    if let Some(source) = project
        .source_value
        .as_deref()
        .filter(|_| project.source_kind.as_deref() == Some("directory"))
    {
        let _ = writeln!(output, "source: {source}");
    }
    let _ = writeln!(output, "tasks: {}", project.tasks_path);
    if let Ok(landing) = pwf_client::project::decode_project_landing(project.landing.clone()) {
        let _ = writeln!(output, "landing: {landing}");
    }
    let tasks_path = pwf_client::project::expand_home(&project.tasks_path);
    for note in notes {
        let _ = write!(output, "note {} ", note.id);
        if note.is_verified {
            output.push_str("[verified] ");
        }
        let _ = write!(output, "{}", note.title);
        if let Some(tasks_path) = &tasks_path {
            let _ = write!(
                output,
                ": {}",
                tasks_path.join(format!("{}.md", note.id)).display()
            );
        }
        output.push('\n');
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_one_line_per_project_with_paused_and_unmanaged_markers() {
        let project = |id: &str, title: &str, status: pb::ProjectStatus| pb::Project {
            id: id.to_string(),
            title: title.to_string(),
            status: status as i32,
            ..Default::default()
        };
        assert_eq!(
            render_projects(&[
                project("ALP", "Alpha", pb::ProjectStatus::Active),
                project("BET", "Beta", pb::ProjectStatus::Paused),
                project("GAM", "Gamma", pb::ProjectStatus::Unmanaged),
            ])
            .unwrap(),
            "ALP Alpha\nBET [paused] Beta\nGAM [unmanaged] Gamma\n"
        );
    }

    #[test]
    fn renders_a_project_with_note_paths() {
        let project = pb::GetProjectResponse {
            id: "ALP".to_string(),
            title: "Alpha".to_string(),
            source_kind: Some("directory".to_string()),
            source_value: Some("/src/alpha".to_string()),
            tasks_path: "/tasks/alpha".to_string(),
            status: pb::ProjectStatus::Active as i32,
            landing: Some(pwf_client::project::project_landing_message(
                pwf_client::project::ProjectLanding::Command("just land".parse().unwrap()),
            )),
            ..Default::default()
        };
        let note = pb::ListedNote {
            id: "ALP-NOTE-0001".to_string(),
            title: "Caching".to_string(),
            is_verified: true,
        };
        assert_eq!(
            render_project(&project, &[note]).unwrap(),
            "ALP Alpha\nsource: /src/alpha\ntasks: /tasks/alpha\nlanding: command `just land`\n\
             note ALP-NOTE-0001 [verified] Caching: /tasks/alpha/ALP-NOTE-0001.md\n"
        );
    }

    #[test]
    fn renders_groups_with_their_open_task_counts() {
        let group = |path: &str, open_member_count| pb::TaskGroup {
            path: path.to_string(),
            open_member_count,
        };
        let mut output = String::new();
        render_groups(
            &[group("release_prep", 0), group("release_prep/docs", 2)],
            &mut output,
        );
        assert_eq!(
            output,
            "group release_prep (0 open)\ngroup release_prep/docs (2 open)\n"
        );
    }
}
