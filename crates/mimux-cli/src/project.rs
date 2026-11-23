use std::{fmt::Write as _, io::IsTerminal as _};

use anstyle::{AnsiColor, Color, Style};
use clap::{ArgGroup, Args, ValueEnum};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    ProfileName, Project, ProjectAffiliation, ProjectId, ProjectStatus,
    connections::ConfiguredServerPort,
};
use mimux_wire::pb::{
    self, GetProjectRequest, ListProjectsRequest, PauseProjectRequest, ProjectStateOutcomeKind,
    ResumeProjectRequest,
};
use serde_json::{Value, json};

use crate::{
    cli::ProjectCommand,
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

pub(crate) mod add;
mod archive;
pub(crate) mod clone;
pub(crate) mod deliver;
pub(crate) mod edit;
pub(crate) mod export;

/// One project by its ID, or every managed project of a kind.
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("selection").required(true).args(["project_id", "kind"])))]
pub(crate) struct SelectionArguments {
    /// Project ID.
    #[arg(value_parser = crate::cli::parse_project_id)]
    project_id: Option<ProjectId>,
    /// Select every managed project of this kind instead.
    #[arg(long, visible_alias = "affiliation", value_enum)]
    kind: Option<Kind>,
    /// Emit each project's outcome as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Kind {
    Personal,
    Work,
}

impl From<Kind> for ProjectAffiliation {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Personal => Self::Personal,
            Kind::Work => Self::Work,
        }
    }
}

/// One value of a project that `project get --field` prints.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum ProjectField {
    Path,
    MuxSessionName,
    DisplayName,
    GitRemote,
    Affiliation,
    Status,
}

/// Which projects `project ls` prints.
enum ProjectListing {
    Active,
    ActiveProfile,
    Profile(ProfileName),
}

impl ProjectListing {
    fn parse(profile: Option<String>) -> Result<Self, Error> {
        match profile {
            None => Ok(Self::Active),
            Some(name) if name.is_empty() => Ok(Self::ActiveProfile),
            Some(name) => ProfileName::try_new(name)
                .map(Self::Profile)
                .map_err(|error| {
                    Error::InvalidInvocation(format!("invalid profile name: {error}"))
                }),
        }
    }
}

pub async fn run(port: ConfiguredServerPort, command: ProjectCommand) -> Result<Outcome, Error> {
    if matches!(command, ProjectCommand::Deliver(_))
        && let Some(outcome) = deliver::nested_delivery()
    {
        return Ok(outcome);
    }
    let client = crate::rpc::connect(port).await?;

    match command {
        ProjectCommand::Add(arguments) => add::run(&client, *arguments).await,
        ProjectCommand::Edit(arguments) => edit::run(&client, *arguments).await,
        ProjectCommand::Appearance(arguments) => edit::appearance(&client, arguments).await,
        ProjectCommand::Upload(arguments) => crate::file::upload_project(&client, arguments).await,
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
        ProjectCommand::Clone(arguments) => clone::run(&client, arguments).await,
        ProjectCommand::Export(arguments) => export::run(&client, *arguments).await,
        ProjectCommand::Deliver(arguments) => deliver::run(&client, *arguments).await,
        ProjectCommand::List { json } => list(&client, json).await,
        ProjectCommand::Ls { profile } => ls(&client, ProjectListing::parse(profile)?).await,
        ProjectCommand::Get { project_id, field } => get(&client, project_id, field).await,
        ProjectCommand::Pause(arguments) => pause(&client, arguments).await,
        ProjectCommand::Resume(arguments) => resume(&client, arguments).await,
        ProjectCommand::Unmanage { project_id, json } => {
            set_management(&client, project_id, false, json).await
        }
        ProjectCommand::Manage { project_id, json } => {
            set_management(&client, project_id, true, json).await
        }
        ProjectCommand::Groups {
            project_id,
            groups,
            json,
        } => set_groups(&client, project_id, groups, json).await,
    }
}

async fn set_management(
    client: &MimuxClient,
    project_id: ProjectId,
    managed: bool,
    json_output: bool,
) -> Result<Outcome, Error> {
    let project_id = project_id.to_string();
    let (change, outcome) = if managed {
        let outcome = client
            .projects()
            .manage_project(request(pb::ManageProjectRequest { project_id }))
            .await
            .map_err(|status| rpc::error(&status))?
            .into_inner()
            .outcome;
        (StateChange::Manage, outcome)
    } else {
        let outcome = client
            .projects()
            .unmanage_project(request(pb::UnmanageProjectRequest { project_id }))
            .await
            .map_err(|status| rpc::error(&status))?
            .into_inner()
            .outcome;
        (StateChange::Unmanage, outcome)
    };
    outcomes_output(change, outcome.as_slice(), json_output)
}

async fn set_groups(
    client: &MimuxClient,
    project_id: ProjectId,
    groups: Vec<String>,
    json_output: bool,
) -> Result<Outcome, Error> {
    let groups = mimux_models::ProjectGroups::try_new(groups)
        .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
    client
        .projects()
        .update_project(request(pb::UpdateProjectRequest {
            project_id: project_id.to_string(),
            changes: Some(pb::ProjectChanges {
                groups: Some(pb::ProjectGroups {
                    groups: groups.to_strings(),
                }),
                ..pb::ProjectChanges::default()
            }),
            acknowledged_warnings: Vec::new(),
        }))
        .await
        .map_err(|status| rpc::error(&status))?;
    Outcome::mutation("Set project groups", project_id.to_string(), json_output)
}

async fn list_projects(client: &MimuxClient) -> Result<Vec<Project>, Error> {
    client
        .projects()
        .list_projects(request(ListProjectsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .projects
        .into_iter()
        .map(decode_project)
        .collect()
}

async fn ls(client: &MimuxClient, listing: ProjectListing) -> Result<Outcome, Error> {
    let projects = list_projects(client).await?;
    let profile = match listing {
        ProjectListing::Active => None,
        ProjectListing::ActiveProfile => Some(
            client
                .profiles()
                .get_active_profile(request(pb::GetActiveProfileRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .profile
                .ok_or_else(|| {
                    Error::NotFound(
                        "this box has no active profile; name one with --profile NAME".to_owned(),
                    )
                })?,
        ),
        ProjectListing::Profile(name) => Some(
            client
                .profiles()
                .list_profiles(request(pb::ListProfilesRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .profiles
                .into_iter()
                .find(|profile| profile.name == name.as_str())
                .ok_or_else(|| Error::NotFound(format!("profile not found: {name}")))?,
        ),
    };
    let listed: Vec<&Project> = match &profile {
        None => projects
            .iter()
            .filter(|project| project.is_active())
            .collect(),
        Some(profile) => profile
            .projects
            .iter()
            .filter_map(|member| {
                projects.iter().find(|project| {
                    project.id().as_ref() == member.project_id && project.is_active()
                })
            })
            .collect(),
    };
    let stdout = listed.iter().fold(String::new(), |mut text, project| {
        let _ = writeln!(
            text,
            "{}\t{}\t{}",
            project.path(),
            project.id(),
            project.display_name()
        );
        text
    });
    Ok(Outcome {
        code: ExitCode::Success,
        stdout,
        stderr: String::new(),
    })
}

async fn list(client: &MimuxClient, json_output: bool) -> Result<Outcome, Error> {
    let projects = list_projects(client).await?;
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

async fn get(
    client: &MimuxClient,
    project_id: ProjectId,
    field: Option<ProjectField>,
) -> Result<Outcome, Error> {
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
    let Some(field) = field else {
        return Outcome::json(ExitCode::Success, &project_json(&project));
    };
    let value = match field {
        ProjectField::Path => project.path().to_string(),
        ProjectField::MuxSessionName => project.mux_session_name().to_string(),
        ProjectField::DisplayName => project.display_name().to_string(),
        ProjectField::GitRemote => project
            .git_remote()
            .map_or_else(String::new, ToString::to_string),
        ProjectField::Affiliation => project.affiliation().as_str().to_owned(),
        ProjectField::Status => project.status().as_str().to_owned(),
    };
    Ok(Outcome::stdout(ExitCode::Success, value))
}

async fn pause(client: &MimuxClient, arguments: SelectionArguments) -> Result<Outcome, Error> {
    use pb::pause_project_request::Selection;
    let selection = match (arguments.project_id, arguments.kind) {
        (Some(project_id), _) => Selection::ProjectId(project_id.to_string()),
        (None, Some(kind)) => Selection::Affiliation(affiliation_value(kind)),
        (None, None) => {
            return Err(Error::InvalidInvocation(
                "name a project ID or --kind".to_owned(),
            ));
        }
    };
    let outcomes = client
        .projects()
        .pause_project(request(PauseProjectRequest {
            selection: Some(selection),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .outcomes;
    outcomes_output(StateChange::Pause, &outcomes, arguments.json)
}

async fn resume(client: &MimuxClient, arguments: SelectionArguments) -> Result<Outcome, Error> {
    use pb::resume_project_request::Selection;
    let selection = match (arguments.project_id, arguments.kind) {
        (Some(project_id), _) => Selection::ProjectId(project_id.to_string()),
        (None, Some(kind)) => Selection::Affiliation(affiliation_value(kind)),
        (None, None) => {
            return Err(Error::InvalidInvocation(
                "name a project ID or --kind".to_owned(),
            ));
        }
    };
    let outcomes = client
        .projects()
        .resume_project(request(ResumeProjectRequest {
            selection: Some(selection),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .outcomes;
    outcomes_output(StateChange::Resume, &outcomes, arguments.json)
}

fn affiliation_value(kind: Kind) -> i32 {
    i32::from(pb::ProjectAffiliation::from(ProjectAffiliation::from(kind)))
}

#[derive(Clone, Copy)]
enum StateChange {
    Pause,
    Resume,
    Unmanage,
    Manage,
}

impl StateChange {
    const fn changed(self) -> &'static str {
        match self {
            Self::Pause => "Paused",
            Self::Resume => "Resumed",
            Self::Unmanage => "Unmanaged",
            Self::Manage => "Managed",
        }
    }

    const fn unchanged(self) -> &'static str {
        match self {
            Self::Pause => "already paused",
            Self::Resume => "already active",
            Self::Unmanage => "already unmanaged",
            Self::Manage => "already managed",
        }
    }
}

fn outcome_name(outcome: ProjectStateOutcomeKind) -> &'static str {
    match outcome {
        ProjectStateOutcomeKind::Changed => "changed",
        ProjectStateOutcomeKind::Held => "held",
        ProjectStateOutcomeKind::Unchanged | ProjectStateOutcomeKind::Unspecified => "unchanged",
    }
}

/// One line per project and a summary, or the outcomes as JSON.
fn outcomes_output(
    change: StateChange,
    outcomes: &[pb::ProjectStateOutcome],
    json_output: bool,
) -> Result<Outcome, Error> {
    if json_output {
        let records = outcomes
            .iter()
            .map(|outcome| json!({"id": outcome.project_id, "outcome": outcome_name(outcome.outcome())}))
            .collect::<Vec<_>>();
        return Outcome::json(ExitCode::Success, &records);
    }
    let mut lines = Vec::with_capacity(outcomes.len() + 1);
    let (mut changed, mut unchanged, mut held) = (0, 0, 0);
    for outcome in outcomes {
        let id = &outcome.project_id;
        lines.push(match outcome.outcome() {
            ProjectStateOutcomeKind::Changed => {
                changed += 1;
                format!("{} {id}", change.changed())
            }
            ProjectStateOutcomeKind::Held => {
                held += 1;
                format!("Held {id}: paused by ID; resume it with `mimux project resume {id}`")
            }
            ProjectStateOutcomeKind::Unchanged | ProjectStateOutcomeKind::Unspecified => {
                unchanged += 1;
                format!("Kept {id}: {}", change.unchanged())
            }
        });
    }
    let noun = |count: usize| if count == 1 { "project" } else { "projects" };
    let mut summary = format!(
        "{} {changed} {}, {unchanged} unchanged",
        change.changed(),
        noun(changed)
    );
    if held > 0 {
        let _ = write!(summary, ", {held} held");
    }
    lines.push(summary);
    Ok(Outcome::success(lines.join("\n")))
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

fn selection_error(error: &mimux_models::ProjectCheckoutSelectionError) -> Error {
    match error {
        mimux_models::ProjectCheckoutSelectionError::NotFound(_) => {
            Error::NotFound(error.to_string())
        }
        mimux_models::ProjectCheckoutSelectionError::Unmanaged(_) => {
            Error::Conflict(error.to_string())
        }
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
        "paused_by": project.status().paused_by().map(mimux_models::ProjectPauseSelector::as_str),
        "git_remote": project.git_remote().map(ToString::to_string),
        "affiliation": project.affiliation().as_str(),
        "groups": project.groups().to_strings(),
        "include_in_full_export": project.include_in_full_export(),
        "build_delivery": project.build_delivery().as_str(),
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
