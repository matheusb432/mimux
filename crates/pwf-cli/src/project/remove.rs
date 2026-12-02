use std::path::PathBuf;

use clap::Args;
use pwf_client::{
    pb::{DeleteProjectRequest, GetProjectResponse},
    project::{ProjectClient, ProjectStatus},
};
use pwf_models::{project::ProjectSelector, settings::ProjectStatusColors};

use super::{get_project_including_paused, output, parse_project_selector};
use crate::{
    confirmation::{ConfirmationAnswer, ConfirmationMode, prompt_error},
    console::Console,
    render::{ConfirmationDefault, ConfirmationDialog, ConfirmationTone, Field},
};

#[derive(Args, Debug)]
pub struct Arguments {
    /// Project ID or name.
    #[arg(value_parser = parse_project_selector)]
    pub id: ProjectSelector,
    /// Skip the removal confirmation (assume yes).
    #[arg(long = "yes", short = 'y')]
    pub assume_yes: bool,
}

pub(super) async fn run(
    arguments: Arguments,
    console: Console,
    colors: ProjectStatusColors,
    client: &ProjectClient,
) -> anyhow::Result<String> {
    let mode = console.confirmation_mode(arguments.assume_yes)?;
    let project =
        RemovedProject::try_from(get_project_including_paused(client, &arguments.id).await?)?;
    if mode == ConfirmationMode::Prompt {
        let answer = console
            .confirm(&removal_dialog(&project))
            .map_err(|error| prompt_error("project removal", error))?;
        if answer == ConfirmationAnswer::Declined {
            return Ok(format!(
                "# remove project {}: aborted\nnothing removed.",
                project.id
            ));
        }
    }
    client
        .delete_project(DeleteProjectRequest {
            id: project.id.clone(),
        })
        .await
        .map_err(crate::rpc_error)?;
    Ok(render_removal(&project, colors, console.color()))
}

/// What a removal names: the project, and the directories it leaves on disk.
struct RemovedProject {
    id: String,
    title: String,
    status: ProjectStatus,
    task_directory: PathBuf,
    source: Option<String>,
}

impl TryFrom<GetProjectResponse> for RemovedProject {
    type Error = anyhow::Error;

    fn try_from(project: GetProjectResponse) -> anyhow::Result<Self> {
        Ok(Self {
            status: output::project_status(project.status)?,
            task_directory: pwf_client::project::expand_home(&project.tasks_path)
                .unwrap_or_else(|| PathBuf::from(&project.tasks_path)),
            source: project
                .source_value
                .filter(|_| project.source_kind.as_deref() == Some("directory")),
            id: project.id,
            title: project.title,
        })
    }
}

const KEPT: &str = "task files and notes in the task directory, and the source checkout";
const DROPPED: &str = "the project in mimux's project list, with its profile places and saved \
                       tabs; pwf's settings for it, with its task numbering, groups, and fold \
                       choices; gtl's settings for it, with its comparison branch, favorite, \
                       and status";

fn removal_dialog(project: &RemovedProject) -> ConfirmationDialog {
    let mut details = vec![
        Field::new("Project", &project.id),
        Field::new("Title", &project.title),
        Field::new("Status", project.status),
        Field::new("Task directory", project.task_directory.display()),
    ];
    if let Some(source) = &project.source {
        details.push(Field::new("Source", source));
    }
    details.push(Field::new("Keeps", KEPT));
    details.push(Field::new("Drops", DROPPED));
    ConfirmationDialog::new(
        "Confirm project removal",
        details,
        "Remove this project?",
        ConfirmationDefault::No,
        ConfirmationTone::Destructive,
    )
}

fn render_removal(project: &RemovedProject, colors: ProjectStatusColors, color_on: bool) -> String {
    let summary = output::render_project_summary(
        &project.id,
        &project.title,
        project.status,
        colors,
        color_on,
    );
    let mut lines = vec![
        format!("Removed project: {summary}"),
        "Kept on disk:".to_owned(),
        format!(
            "  task files and notes: {}",
            project.task_directory.display()
        ),
    ];
    if let Some(source) = &project.source {
        lines.push(format!("  source checkout: {source}"));
    }
    lines.extend([
        "Dropped:".to_owned(),
        "  mimux's project entry, with its profile places and saved tabs".to_owned(),
        "  pwf's settings, with its task numbering, groups, and fold choices".to_owned(),
        "  gtl's settings, with its comparison branch, favorite, and status".to_owned(),
        "pwf no longer opens or searches these tasks; their files stay readable in the task \
         directory."
            .to_owned(),
    ]);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(source: Option<&str>) -> RemovedProject {
        RemovedProject {
            id: "SHOP".to_owned(),
            title: "shop-server".to_owned(),
            status: ProjectStatus::Paused,
            task_directory: PathBuf::from("/vault/projects/shop"),
            source: source.map(ToOwned::to_owned),
        }
    }

    #[test]
    fn removal_names_the_task_directory_it_keeps_and_the_rows_it_drops() {
        assert_eq!(
            render_removal(
                &project(Some("~/projects/shop-server")),
                ProjectStatusColors::default(),
                false
            ),
            "Removed project: SHOP :: shop-server (paused)\n\
             Kept on disk:\n  \
             task files and notes: /vault/projects/shop\n  \
             source checkout: ~/projects/shop-server\n\
             Dropped:\n  \
             mimux's project entry, with its profile places and saved tabs\n  \
             pwf's settings, with its task numbering, groups, and fold choices\n  \
             gtl's settings, with its comparison branch, favorite, and status\n\
             pwf no longer opens or searches these tasks; their files stay readable in the task \
             directory."
        );
    }

    #[test]
    fn removal_of_a_project_without_a_source_names_no_checkout() {
        let rendered = render_removal(&project(None), ProjectStatusColors::default(), false);
        assert!(!rendered.contains("source checkout"), "{rendered}");
    }
}
