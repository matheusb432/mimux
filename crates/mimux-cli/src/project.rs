use std::io::IsTerminal as _;

use anstyle::{AnsiColor, Color, Style};
use mimux_client::{MimuxClient, request};
use mimux_models::{Project, ProjectId, ProjectStatus, connections::ConfiguredServerPort};
use mimux_wire::pb::{
    GetProjectRequest, ListProjectsRequest, PauseProjectRequest, ResumeProjectRequest,
};
use serde_json::{Value, json};

use crate::{
    cli::ProjectCommand,
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

pub(crate) mod add;
pub(crate) mod edit;

pub async fn run(port: ConfiguredServerPort, command: ProjectCommand) -> Result<Outcome, Error> {
    let client = crate::rpc::connect(port).await?;

    match command {
        ProjectCommand::Add(arguments) => add::run(&client, *arguments).await,
        ProjectCommand::Edit(arguments) => edit::run(&client, *arguments).await,
        ProjectCommand::Appearance(arguments) => edit::appearance(&client, arguments).await,
        ProjectCommand::Upload(arguments) => {
            crate::file::upload(&client, Some(arguments.project_id), arguments.upload).await
        }
        ProjectCommand::Delete { project_id, json } => {
            client
                .projects()
                .delete_project(request(mimux_wire::pb::DeleteProjectRequest {
                    project_id: project_id.to_string(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            Outcome::mutation("Deleted project", project_id.to_string(), json)
        }
        ProjectCommand::Sessions {
            project_id,
            session_names,
            json,
        } => {
            client
                .projects()
                .create_project_terminal_sessions(request(
                    mimux_wire::pb::CreateProjectTerminalSessionsRequest {
                        project_id: project_id.to_string(),
                        session_names: session_names.iter().map(ToString::to_string).collect(),
                        host: None,
                    },
                ))
                .await
                .map_err(|status| {
                    let error = mimux_client::RpcError::from_status(&status);
                    if let Some(detail) = error.detail()
                        && !detail.created_session_names.is_empty()
                    {
                        Error::Unexpected(format!(
                            "{}; sessions already created: {}",
                            error.message(),
                            detail.created_session_names.join(", ")
                        ))
                    } else {
                        rpc::error(&status)
                    }
                })?;
            if json {
                Outcome::json(
                    ExitCode::Success,
                    &json!({"id": project_id.to_string(), "session_names": session_names.iter().map(ToString::to_string).collect::<Vec<_>>()}),
                )
            } else {
                Ok(Outcome::success(format!(
                    "Created sessions for {project_id}: {}",
                    session_names
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )))
            }
        }
        ProjectCommand::List { json } => list(&client, json).await,
        ProjectCommand::Get { project_id } => get(&client, project_id).await,
        ProjectCommand::Pause { project_id, json } => pause(&client, project_id, json).await,
        ProjectCommand::Resume { project_id, json } => resume(&client, project_id, json).await,
    }
}

async fn list(client: &MimuxClient, json_output: bool) -> Result<Outcome, Error> {
    let projects = client
        .projects()
        .list_projects(request(ListProjectsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .projects
        .into_iter()
        .map(decode_project)
        .collect::<Result<Vec<_>, _>>()?;
    if json_output {
        let records = projects.iter().map(project_json).collect::<Vec<_>>();
        Outcome::json(ExitCode::Success, &records)
    } else if projects.is_empty() {
        Ok(Outcome {
            code: ExitCode::Success,
            stdout: String::new(),
            stderr: String::new(),
        })
    } else {
        Ok(Outcome::success(
            projects
                .iter()
                .map(render_project_summary)
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }
}

async fn get(client: &MimuxClient, project_id: ProjectId) -> Result<Outcome, Error> {
    let response = client
        .projects()
        .get_project(request(GetProjectRequest {
            project_id: project_id.to_string(),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let project = response
        .project
        .ok_or_else(|| {
            Error::Unexpected("Mimux returned a project response without a project".to_owned())
        })
        .and_then(decode_project)?;
    Outcome::json(ExitCode::Success, &project_json(&project))
}

async fn pause(
    client: &MimuxClient,
    project_id: ProjectId,
    json_output: bool,
) -> Result<Outcome, Error> {
    client
        .projects()
        .pause_project(request(PauseProjectRequest {
            project_id: project_id.to_string(),
        }))
        .await
        .map_err(|status| rpc::error(&status))?;
    mutation_output("Paused", ProjectStatus::Paused, &project_id, json_output)
}

async fn resume(
    client: &MimuxClient,
    project_id: ProjectId,
    json_output: bool,
) -> Result<Outcome, Error> {
    client
        .projects()
        .resume_project(request(ResumeProjectRequest {
            project_id: project_id.to_string(),
        }))
        .await
        .map_err(|status| rpc::error(&status))?;
    mutation_output("Resumed", ProjectStatus::Active, &project_id, json_output)
}

fn mutation_output(
    action: &str,
    status: ProjectStatus,
    project_id: &ProjectId,
    json_output: bool,
) -> Result<Outcome, Error> {
    if json_output {
        Outcome::json(
            ExitCode::Success,
            &json!({"id": project_id.to_string(), "status": status.as_str()}),
        )
    } else {
        Ok(Outcome::success(format!(
            "{action} project: {}",
            render_project_identifier(project_id.as_ref(), status)
        )))
    }
}

fn decode_project(project: mimux_wire::pb::Project) -> Result<Project, Error> {
    project
        .try_into()
        .map_err(|error: mimux_wire::DecodeModelError| {
            Error::Unexpected(format!("Mimux returned invalid project data: {error}"))
        })
}

fn render_project_summary(project: &Project) -> String {
    let status = project.status().as_str();
    let identifier = render_project_identifier(project.id().as_ref(), project.status());
    format!("{identifier} :: {} ({status})", project.display_name())
}

fn render_project_identifier(identifier: &str, status: ProjectStatus) -> String {
    if color_enabled() {
        let color = Color::Ansi(if status.is_active() {
            AnsiColor::Cyan
        } else {
            AnsiColor::BrightBlack
        });
        let style = Style::new().bold().fg_color(Some(color));
        format!("{}{identifier}{}", style.render(), style.render_reset())
    } else {
        identifier.to_owned()
    }
}

fn color_enabled() -> bool {
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if std::env::var_os("CLICOLOR_FORCE").is_some() {
        return true;
    }
    std::io::stdout().is_terminal() && !std::env::var("TERM").is_ok_and(|term| term == "dumb")
}

fn project_json(project: &Project) -> Value {
    json!({
        "id": project.id().to_string(),
        "display_name": project.display_name().to_string(),
        "directory": project.path().to_string(),
        "mux_session_name": project.mux_session_name().to_string(),
        "color": project.configured_color().map(|color| color.to_string()),
        "status": project.status().as_str(),
        "appearance": {
            "icon": project.appearance().icon().as_str(),
            "color": project.appearance().color().to_string(),
            "color_override": project.appearance().color_override().map(|color| color.to_string()),
            "terminal_tab_title": project.appearance().terminal_tab_title().as_str(),
        },
        "viewable_extensions": project.viewable_extensions().as_slice().iter().map(ToString::to_string).collect::<Vec<_>>(),
        "quick_read_mode": project.quick_read_mode().as_str(),
        "file_ignore_mode": project.file_ignore_mode().as_str(),
        "upload_directory": {
            "kind": project.upload_directory().kind().as_str(),
            "path": project.upload_directory().as_str(),
        },
        "push_notifications": project.push_notifications().as_str(),
        "terminal_layout": {
            "terminal_layout_id": project.terminal_layout().selection().map(|id| *id.as_ref()),
        },
    })
}
