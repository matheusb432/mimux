use anyhow::Context as _;
use pwf_client::{
    pb::{
        AddProjectResponse, GetProjectResponse, PauseProjectResponse, Project,
        RenameProjectResponse, ResumeProjectResponse,
    },
    project::{ProjectStatus, decode_project_status},
};
use serde::Serialize;

#[derive(Clone, Copy)]
pub(super) enum ProjectMutationAction {
    Added,
    Edited,
    Renamed,
    Paused,
    Resumed,
    AlreadyPaused,
    AlreadyActive,
}

pub(super) fn render_mutation(
    action: ProjectMutationAction,
    project: impl TryInto<ProjectOutput, Error = anyhow::Error>,
    colors: pwf_models::settings::ProjectStatusColors,
    color_on: bool,
) -> anyhow::Result<String> {
    let label = match action {
        ProjectMutationAction::Added => "Added",
        ProjectMutationAction::Edited => "Edited",
        ProjectMutationAction::Renamed => "Renamed",
        ProjectMutationAction::Paused => "Paused",
        ProjectMutationAction::Resumed => "Resumed",
        ProjectMutationAction::AlreadyPaused => "Already paused",
        ProjectMutationAction::AlreadyActive => "Already active",
    };
    let project = project.try_into()?;
    let summary = render_project_summary(
        &project.id,
        &project.title,
        project.status.into(),
        colors,
        color_on,
    );
    Ok(format!("{label} project: {summary}"))
}

/// `ID :: title`, followed by `(paused)` or `(unmanaged)` for a project that is not active.
pub(super) fn render_project_summary(
    id: &str,
    title: &str,
    status: ProjectStatus,
    colors: pwf_models::settings::ProjectStatusColors,
    color_on: bool,
) -> String {
    let color = if status.is_active() {
        colors.active()
    } else {
        colors.paused()
    };
    let summary =
        crate::render::render_summary(id, title, crate::render::rgb_color(color), color_on);
    if status.is_active() {
        summary
    } else {
        format!("{summary} ({status})")
    }
}

/// Decodes the status every project response carries.
pub(super) fn project_status(value: i32) -> anyhow::Result<ProjectStatus> {
    decode_project_status(value).context("pwf-server returned an invalid project")
}

#[derive(Serialize)]
pub(super) struct ProjectOutput {
    id: String,
    title: String,
    source: Option<ProjectSourceOutput>,
    tasks: ProjectTasksOutput,
    created_at: String,
    status: ProjectStatusOutput,
    obsidian_vault: Option<String>,
    snapshot_enabled: bool,
    landing: LandingOutput,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum ProjectStatusOutput {
    Active,
    Paused,
    Unmanaged,
}

impl From<ProjectStatus> for ProjectStatusOutput {
    fn from(status: ProjectStatus) -> Self {
        match status {
            ProjectStatus::Active => Self::Active,
            ProjectStatus::Paused => Self::Paused,
            ProjectStatus::Unmanaged => Self::Unmanaged,
        }
    }
}

impl From<ProjectStatusOutput> for ProjectStatus {
    fn from(status: ProjectStatusOutput) -> Self {
        match status {
            ProjectStatusOutput::Active => Self::Active,
            ProjectStatusOutput::Paused => Self::Paused,
            ProjectStatusOutput::Unmanaged => Self::Unmanaged,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
enum LandingOutput {
    Off,
    Builtin,
    Command { command: String },
}

/// The server always sends a landing; an absent one reads as the default, off.
impl From<Option<pwf_client::pb::ProjectLanding>> for LandingOutput {
    fn from(landing: Option<pwf_client::pb::ProjectLanding>) -> Self {
        use pwf_client::pb::project_landing::Mode;

        match landing.and_then(|landing| landing.mode) {
            None | Some(Mode::Off(_)) => Self::Off,
            Some(Mode::Builtin(_)) => Self::Builtin,
            Some(Mode::Command(command)) => Self::Command { command },
        }
    }
}

#[derive(Serialize)]
struct ProjectSourceOutput {
    kind: ProjectSourceKindOutput,
    value: String,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum ProjectSourceKindOutput {
    Directory,
}

#[derive(Serialize)]
struct ProjectTasksOutput {
    kind: ProjectTasksKindOutput,
    path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum ProjectTasksKindOutput {
    Directory,
}

#[derive(Serialize)]
struct ProjectStateChangeOutput {
    project: ProjectOutput,
    changed: bool,
}

pub(super) fn render_response(
    response: impl TryInto<ProjectOutput, Error = anyhow::Error>,
) -> anyhow::Result<String> {
    render(&response.try_into()?).map_err(Into::into)
}

pub(super) fn projects(projects: Vec<Project>) -> anyhow::Result<String> {
    render(
        &projects
            .into_iter()
            .map(ProjectOutput::try_from)
            .collect::<anyhow::Result<Vec<_>>>()?,
    )
    .map_err(Into::into)
}

pub(super) fn render_pause_project(response: PauseProjectResponse) -> anyhow::Result<String> {
    state_change(response.project, response.changed)
}

pub(super) fn render_resume_project(response: ResumeProjectResponse) -> anyhow::Result<String> {
    state_change(response.project, response.changed)
}

fn state_change(project: Option<Project>, changed: bool) -> anyhow::Result<String> {
    let project =
        project.context("pwf-server returned a project state change without a project")?;
    render(&ProjectStateChangeOutput {
        project: ProjectOutput::try_from(project)?,
        changed,
    })
    .map_err(Into::into)
}

fn render(value: &impl Serialize) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(value)
}

impl TryFrom<Project> for ProjectOutput {
    type Error = anyhow::Error;

    fn try_from(project: Project) -> anyhow::Result<Self> {
        Ok(Self {
            id: project.id,
            title: project.title,
            source: project.source_value.map(|value| ProjectSourceOutput {
                kind: ProjectSourceKindOutput::Directory,
                value,
            }),
            tasks: ProjectTasksOutput {
                kind: ProjectTasksKindOutput::Directory,
                path: project.tasks_path,
            },
            created_at: project.created_at,
            status: project_status(project.status)?.into(),
            obsidian_vault: project.obsidian_vault,
            snapshot_enabled: project.snapshot_enabled,
            landing: project.landing.into(),
        })
    }
}

impl TryFrom<AddProjectResponse> for ProjectOutput {
    type Error = anyhow::Error;

    fn try_from(response: AddProjectResponse) -> anyhow::Result<Self> {
        Ok(Self {
            id: response.id,
            title: response.title,
            source: response.source_value.map(|value| ProjectSourceOutput {
                kind: ProjectSourceKindOutput::Directory,
                value,
            }),
            tasks: ProjectTasksOutput {
                kind: ProjectTasksKindOutput::Directory,
                path: response.tasks_path,
            },
            created_at: response.created_at,
            status: project_status(response.status)?.into(),
            obsidian_vault: response.obsidian_vault,
            snapshot_enabled: response.snapshot_enabled,
            landing: response.landing.into(),
        })
    }
}

impl TryFrom<GetProjectResponse> for ProjectOutput {
    type Error = anyhow::Error;

    fn try_from(response: GetProjectResponse) -> anyhow::Result<Self> {
        Ok(Self {
            id: response.id,
            title: response.title,
            source: response.source_value.map(|value| ProjectSourceOutput {
                kind: ProjectSourceKindOutput::Directory,
                value,
            }),
            tasks: ProjectTasksOutput {
                kind: ProjectTasksKindOutput::Directory,
                path: response.tasks_path,
            },
            created_at: response.created_at,
            status: project_status(response.status)?.into(),
            obsidian_vault: response.obsidian_vault,
            snapshot_enabled: response.snapshot_enabled,
            landing: response.landing.into(),
        })
    }
}

impl TryFrom<RenameProjectResponse> for ProjectOutput {
    type Error = anyhow::Error;

    fn try_from(response: RenameProjectResponse) -> anyhow::Result<Self> {
        Ok(Self {
            id: response.id,
            title: response.title,
            source: response.source_value.map(|value| ProjectSourceOutput {
                kind: ProjectSourceKindOutput::Directory,
                value,
            }),
            tasks: ProjectTasksOutput {
                kind: ProjectTasksKindOutput::Directory,
                path: response.tasks_path,
            },
            created_at: response.created_at,
            status: project_status(response.status)?.into(),
            obsidian_vault: response.obsidian_vault,
            snapshot_enabled: response.snapshot_enabled,
            landing: response.landing.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use pwf_client::project::ProjectStatus;
    use pwf_models::settings::ProjectStatusColors;

    use super::render_project_summary;

    #[test]
    fn summaries_mark_projects_that_are_not_active() {
        let summary = |status| {
            render_project_summary(
                "SHOP",
                "shop-server",
                status,
                ProjectStatusColors::default(),
                false,
            )
        };
        assert_eq!(summary(ProjectStatus::Active), "SHOP :: shop-server");
        assert_eq!(
            summary(ProjectStatus::Paused),
            "SHOP :: shop-server (paused)"
        );
        assert_eq!(
            summary(ProjectStatus::Unmanaged),
            "SHOP :: shop-server (unmanaged)"
        );
    }
}
