//! Read-only project lookups; project administration stays on the CLI.

use std::fmt::Write as _;

use mimux_client::request;
use mimux_models::{Profile, Project, ProjectId};
use mimux_wire::pb;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, connection::Server};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Project ID; omit to list every project.
    id: Option<String>,
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let id = parameters
        .id
        .map(|id| {
            ProjectId::try_new(id.clone())
                .map_err(|_| ToolError::InvalidInput(format!("{id:?} is not a project ID")))
        })
        .transpose()?;
    let connection = server.connect().await?;
    let mut projects = connection.client.projects();
    let Some(id) = id else {
        let listed = projects
            .list_projects(request(pb::ListProjectsRequest {}))
            .await
            .map_err(ToolError::rpc)?
            .into_inner()
            .projects
            .into_iter()
            .map(decode_project)
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(render_projects(&listed));
    };
    let project = projects
        .get_project(request(pb::GetProjectRequest {
            project_id: id.to_string(),
        }))
        .await
        .map_err(ToolError::rpc)?
        .into_inner()
        .project
        .ok_or(ToolError::InvalidResponse {
            what: "project",
            source: mimux_wire::DecodeModelError::MissingField("project"),
        })
        .and_then(decode_project)?;
    let profiles = Vec::<Profile>::try_from(
        connection
            .client
            .profiles()
            .list_profiles(request(pb::ListProfilesRequest {}))
            .await
            .map_err(ToolError::rpc)?
            .into_inner(),
    )
    .map_err(|source| ToolError::InvalidResponse {
        what: "profiles",
        source,
    })?;
    Ok(render_project(&project, &profiles))
}

fn decode_project(project: pb::Project) -> Result<Project, ToolError> {
    Project::try_from(project).map_err(|source| ToolError::InvalidResponse {
        what: "project",
        source,
    })
}

/// `MUX [paused] Mimux`, or `[unmanaged]`, the line that starts both forms.
fn heading(project: &Project) -> String {
    let paused = if project.is_active() {
        String::new()
    } else {
        format!(" [{}]", project.status().as_str())
    };
    format!("{}{paused} {}", project.id(), project.display_name())
}

fn render_projects(projects: &[Project]) -> String {
    let mut text = String::new();
    for project in projects {
        let _ = writeln!(text, "{}: {}", heading(project), project.path());
    }
    if text.is_empty() {
        text.push_str("no projects\n");
    }
    text
}

fn render_project(project: &Project, profiles: &[Profile]) -> String {
    let mut text = heading(project);
    let _ = write!(
        text,
        "\ndirectory: {}\nsession: {}\n",
        project.path(),
        project.mux_session_name()
    );
    let memberships = profiles
        .iter()
        .filter(|profile| {
            profile
                .projects()
                .iter()
                .any(|member| member.id() == project.id())
        })
        .map(|profile| profile.name().to_string())
        .collect::<Vec<_>>();
    if !memberships.is_empty() {
        let _ = writeln!(text, "profiles: {}", memberships.join(", "));
    }
    text
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProfileFileFilter, ProfileId, ProfileName, ProjectMuxSessionName, ProjectName, ProjectPath,
        ProjectStatus, profiles::appearance::ProfileAppearance,
    };

    use super::*;

    fn project(id: &str, name: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(name.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(name.to_lowercase()).unwrap(),
            ProjectPath::try_new(format!("/src/{}", name.to_lowercase()).into()).unwrap(),
            None,
            status,
        )
    }

    fn profile(id: i64, name: &str, projects: &[&str]) -> Profile {
        Profile::try_new(
            ProfileId::try_new(id).unwrap(),
            ProfileName::try_new(name.to_owned()).unwrap(),
            projects
                .iter()
                .map(|id| ProjectId::try_new((*id).to_owned()).unwrap()),
            ProfileFileFilter::default(),
            ProfileAppearance::candidates().next().unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn lists_one_line_per_project_with_paused_markers() {
        assert_eq!(
            render_projects(&[
                project("MUX", "Mimux", ProjectStatus::Active),
                project("PWF", "Pwf", ProjectStatus::PAUSED),
            ]),
            "MUX Mimux: /src/mimux\nPWF [paused] Pwf: /src/pwf\n"
        );
        assert_eq!(render_projects(&[]), "no projects\n");
    }

    #[test]
    fn shows_a_project_with_the_profiles_it_belongs_to() {
        let mimux = project("MUX", "Mimux", ProjectStatus::Active);
        let profiles = [
            profile(1, "Main", &["MUX", "PWF"]),
            profile(2, "Music", &["POD"]),
            profile(3, "Work", &["MUX"]),
        ];

        assert_eq!(
            render_project(&mimux, &profiles),
            "MUX Mimux\ndirectory: /src/mimux\nsession: mimux\nprofiles: Main, Work\n"
        );
        assert_eq!(
            render_project(&mimux, &[]),
            "MUX Mimux\ndirectory: /src/mimux\nsession: mimux\n"
        );
    }
}
