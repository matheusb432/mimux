use clap::Args;
use pwf_client::{
    pb::{GetProjectRequest, GetTaskRecordRequest, GetTaskRequest, ProjectStatusFilter, TaskClaim},
    project::ProjectClient,
    task::TaskClient,
};
use pwf_models::{
    settings::{TaskBodyLinesMax, UserSettings},
    task::Task,
};

use super::{ContentFormat, ContentSelection, batch::Identifiers, render::content};
use crate::console::Console;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifier: Identifiers,
    /// Print the task's file path.
    #[arg(long)]
    pub(crate) path: bool,
    /// Full content format. Defaults to rich on terminals and md when redirected.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "", value_parser = ContentSelection::parse, value_name = "rich|md|json", conflicts_with = "path")]
    pub(crate) long: Option<ContentSelection>,
    /// Cap body source lines in interactive rich output; 0 shows the complete body.
    #[arg(long, value_name = "LINES", conflicts_with = "path")]
    pub(crate) body_lines: Option<TaskBodyLinesMax>,
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
    projects: &ProjectClient,
) -> anyhow::Result<String> {
    let ids = arguments.identifier.ids();
    let format = arguments
        .long
        .unwrap_or(ContentSelection::Automatic)
        .resolve(console);
    if format == ContentFormat::Json {
        let mut tasks = Vec::new();
        for id in ids {
            let (task, project, grouping, claim) =
                read_json_task(id.as_ref(), client, projects).await?;
            if ids.len() == 1 {
                return content::json(&task, project, &grouping, claim.as_ref());
            }
            tasks.push((task, project, grouping, claim));
        }
        return content::json_batch(&tasks);
    }
    let mut output = Vec::new();
    let body_lines_max = if console.stdout_terminal() {
        arguments
            .body_lines
            .unwrap_or_else(|| settings.task_body_lines_max())
    } else {
        TaskBodyLinesMax::default()
    };
    for id in ids {
        let response = client
            .get_task_record(GetTaskRecordRequest { id: id.to_string() })
            .await
            .map_err(crate::rpc_error)?;
        let record = response
            .record
            .ok_or_else(|| anyhow::anyhow!("pwf-server returned an empty task record"))?;
        output.push(if arguments.path {
            record.locator
        } else if format == ContentFormat::Rich {
            content::rich_projected(
                &content::TaskContent::from(&record)
                    .with_claim(response.claim.as_ref())
                    .with_grouping(response.group.as_deref(), response.fold_choice)
                    .with_body_lines_max(body_lines_max),
                settings,
                console.color(),
                console.stdout_columns(),
            )?
        } else {
            record.source
        });
    }
    Ok(output.join("\n"))
}

/// Reads the task, project title, grouping, and live claim that JSON task output reports.
pub(super) async fn read_json_task(
    id: &str,
    client: &TaskClient,
    projects: &ProjectClient,
) -> anyhow::Result<(Task, String, content::TaskGrouping, Option<TaskClaim>)> {
    let task = client
        .get_task(GetTaskRequest { id: id.to_string() })
        .await
        .map_err(crate::rpc_error)?;
    let project = projects
        .get_project(GetProjectRequest {
            project: task.id.project_id().to_string(),
            status: ProjectStatusFilter::IncludingPaused as i32,
        })
        .await
        .map_err(crate::rpc_error)?;
    let record = client
        .get_task_record(GetTaskRecordRequest { id: id.to_string() })
        .await
        .map_err(crate::rpc_error)?;
    let grouping = content::TaskGrouping {
        group: record.group,
        fold_choice: record.fold_choice,
    };
    Ok((task, project.title, grouping, record.claim))
}
