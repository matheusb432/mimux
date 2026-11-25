use std::collections::HashSet;

use clap::{Args, Subcommand};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, ProjectId, ProjectMoveDirection,
    connections::ConfiguredServerPort,
    profiles::{
        appearance::ProfileAppearance,
        update::{ObservedChange, ProfileUpdate},
    },
};
use mimux_wire::pb;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    error::Error,
    json::{DecodeJson, Json},
    output::{ExitCode, Outcome},
    rpc,
};

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Add a profile from {"name":"work"}.
    Add {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::CreateProfileRequest>,
    },
    /// List all profiles in saved order.
    List,
    /// Get a complete profile as JSON.
    Get { id: ProfileId },
    /// Get the active profile as JSON without creating one.
    Active,
    /// Create and select the initial profile when the workspace has none.
    EnsureActive,
    /// Rename the profile, replace its ordered projects, or both, each with what was observed.
    #[command(after_long_help = r#"Examples:
  mimux profile edit 1 '{"name":"Work","name_observed":"Job"}'
  mimux profile edit 1 '{"projects":["MUX","APP"],"projects_observed":["MUX"]}'"#)]
    Edit {
        id: ProfileId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<ProfileEdit>,
    },
    /// Delete a profile and its saved tabs.
    Delete { id: ProfileId },
    /// Select the active profile.
    Activate { id: ProfileId },
    /// Set Files scope to `profile_projects` or `all_files`.
    FileFilter {
        id: ProfileId,
        #[arg(value_parser = parse_file_filter)]
        filter: ProfileFileFilter,
    },
    /// Change icon and color, supplying the observed appearance.
    #[command(after_long_help = r##"Example:
  mimux profile appearance 1 '{"appearance":{"icon":"terminal","color":"#f47700"},"appearance_observed":{"icon":"folder-git-2","color":"#f47700"}}'"##)]
    Appearance {
        id: ProfileId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::UpdateProfileAppearanceRequest>,
    },
    /// Change the selected terminal layout with an observed-selection precondition.
    #[command(after_long_help = r#"Example:
  mimux profile layout 1 '{"terminal_layout":{"terminal_layout_id":2},"terminal_layout_observed":{"terminal_layout_id":null}}'"#)]
    Layout {
        id: ProfileId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::UpdateProfileTerminalLayoutRequest>,
    },
    /// Append, remove, or move projects in a profile.
    Projects {
        #[command(subcommand)]
        command: ProjectsCommand,
    },
    /// Open or close saved tabs without terminating their sessions.
    Tabs {
        #[command(subcommand)]
        command: TabsCommand,
    },
}

#[derive(Debug, Subcommand)]
enum ProjectsCommand {
    /// Append projects atomically, retaining existing memberships.
    Add {
        id: ProfileId,
        #[arg(required = true, num_args = 1.., value_parser = crate::cli::parse_project_id)]
        projects: Vec<ProjectId>,
    },
    /// Remove one project from the profile and close its saved tabs there.
    Remove {
        id: ProfileId,
        #[arg(value_parser = crate::cli::parse_project_id)]
        project_id: ProjectId,
    },
    /// Move one project up or down, guarding the observed position and neighbor.
    #[command(after_long_help = r#"Example (positions start at zero):
  mimux profile projects move 1 '{"project_id":"APP","position":1,"direction":"up","adjacent_project_id":"MUX"}'"#)]
    Move {
        id: ProfileId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::MoveProfileProjectRequest>,
    },
}

#[derive(Debug, Subcommand)]
enum TabsCommand {
    /// Get the saved tab snapshot as JSON through the authenticated profile stream.
    List { id: ProfileId },
    /// Save an open tab for a session managed by this profile.
    Open {
        id: ProfileId,
        #[arg(value_parser = crate::terminal::parse_session_name)]
        session_name: mimux_models::SessionName,
        /// A configured `[remote] hosts` alias that runs the session.
        #[arg(long, value_parser = crate::terminal::parse_remote_host)]
        host: Option<mimux_models::RemoteHost>,
    },
    /// Close saved tabs in this profile, preserving the session processes.
    Close {
        id: ProfileId,
        #[arg(required = true, num_args = 1.., value_parser = crate::terminal::parse_session_name)]
        session_names: Vec<mimux_models::SessionName>,
        /// A configured `[remote] hosts` alias that runs the sessions.
        #[arg(long, value_parser = crate::terminal::parse_remote_host)]
        host: Option<mimux_models::RemoteHost>,
    },
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let client = crate::rpc::connect(port).await?;
    let json_output = arguments.json;
    let id = match arguments.command {
        Command::Add { payload } => {
            let id = client
                .profiles()
                .create_profile(request(payload.0))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .profile_id;
            return Outcome::mutation("Added profile", id, json_output);
        }
        Command::EnsureActive => {
            let id = client
                .profiles()
                .ensure_active_profile(request(pb::EnsureActiveProfileRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .profile_id;
            return Outcome::mutation("Active profile", id, json_output);
        }
        Command::List => return list(&client, json_output).await,
        Command::Get { id } => return get(&client, id).await,
        Command::Active => return active(&client).await,
        Command::Edit { id, payload } => {
            let update = ProfileUpdate {
                profile_id: id,
                name: payload.0.name,
                projects: payload.0.projects,
            };
            client
                .profiles()
                .update_profile(request((&update).into()))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Delete { id } => {
            client
                .profiles()
                .delete_profile(request(pb::DeleteProfileRequest {
                    profile_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            return Outcome::mutation("Deleted profile", id.into_inner(), json_output);
        }
        Command::Activate { id } => {
            client
                .profiles()
                .set_active_profile(request(pb::SetActiveProfileRequest {
                    profile_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::FileFilter { id, filter } => {
            client
                .profiles()
                .set_profile_file_filter(request(pb::SetProfileFileFilterRequest {
                    profile_id: id.into_inner(),
                    file_filter: i32::from(pb::ProfileFileFilter::from(filter)),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Appearance { id, payload } => {
            let mut value = payload.0;
            value.profile_id = id.into_inner();
            client
                .profiles()
                .update_profile_appearance(request(value))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Layout { id, payload } => {
            let mut value = payload.0;
            value.profile_id = id.into_inner();
            client
                .profiles()
                .update_profile_terminal_layout(request(value))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Projects { command } => projects(&client, command).await?,
        Command::Tabs { command } => return tabs(&client, port, command, json_output).await,
    };
    Outcome::mutation("Updated profile", id.into_inner(), json_output)
}

async fn list(client: &MimuxClient, json_output: bool) -> Result<Outcome, Error> {
    let records = client
        .profiles()
        .list_profiles(request(pb::ListProfilesRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .profiles
        .into_iter()
        .map(profile_json)
        .collect::<Result<Vec<_>, _>>()?;
    Outcome::collection(&records, json_output, |record| {
        format!(
            "{} :: {}",
            record["id"],
            record["name"].as_str().unwrap_or_default()
        )
    })
}

async fn active(client: &MimuxClient) -> Result<Outcome, Error> {
    let profile = client
        .profiles()
        .get_active_profile(request(pb::GetActiveProfileRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .profile;
    profile_output(profile)
}

async fn get(client: &MimuxClient, id: ProfileId) -> Result<Outcome, Error> {
    let profile = client
        .profiles()
        .get_profile(request(pb::GetProfileRequest {
            profile_id: id.into_inner(),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .profile;
    profile_output(profile)
}

async fn projects(client: &MimuxClient, command: ProjectsCommand) -> Result<ProfileId, Error> {
    let id = match command {
        ProjectsCommand::Add { id, projects } => {
            client
                .profiles()
                .add_profile_projects(request(pb::AddProfileProjectsRequest {
                    profile_id: id.into_inner(),
                    project_ids: projects.iter().map(ToString::to_string).collect(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        ProjectsCommand::Remove { id, project_id } => {
            client
                .profiles()
                .delete_profile_project(request(pb::DeleteProfileProjectRequest {
                    profile_id: id.into_inner(),
                    project_id: project_id.to_string(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        ProjectsCommand::Move { id, payload } => {
            let mut value = payload.0;
            value.profile_id = id.into_inner();
            client
                .profiles()
                .move_profile_project(request(value))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
    };
    Ok(id)
}

async fn tabs(
    client: &MimuxClient,
    port: ConfiguredServerPort,
    command: TabsCommand,
    json_output: bool,
) -> Result<Outcome, Error> {
    let id = match command {
        TabsCommand::List { id } => {
            let bootstrap = client
                .connections()
                .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner();
            let connection = mimux_client::streaming::StreamConnection::connect(
                bootstrap,
                &format!("http://127.0.0.1:{port}"),
            )
            .await
            .map_err(|error| Error::Unavailable(error.to_string()))?;
            let message = async {
                let mut stream = connection
                    .open(pb::stream_open::Request::ProfileTabs(
                        pb::WatchProfileTerminalTabsRequest {
                            held_fingerprint: None,
                            profile_id: id.into_inner(),
                        },
                    ))
                    .await
                    .map_err(|error| Error::Unavailable(error.to_string()))?;
                tokio::time::timeout(
                    std::time::Duration::from_secs(15),
                    stream.message::<pb::WatchProfileTerminalTabsResponse>(),
                )
                .await
                .map_err(|_| Error::Unavailable("profile tabs snapshot timed out".into()))?
                .map_err(|error| Error::Unavailable(error.to_string()))?
                .ok_or_else(|| {
                    Error::Unexpected("profile tabs stream closed without a snapshot".into())
                })
            }
            .await;
            connection.close().await;
            let tabs = message?
                .tabs
                .ok_or_else(|| Error::Unexpected("Mimux omitted profile tabs".into()))?;
            let tabs = mimux_models::ProfileTerminalTabs::try_from(tabs)
                .map_err(|error| Error::Unexpected(error.to_string()))?;
            return Outcome::json(
                ExitCode::Success,
                &json!({"id": *tabs.profile_id().as_ref(), "tabs": tabs.tabs().iter().map(tab_json).collect::<Vec<_>>()}),
            );
        }
        TabsCommand::Open {
            id,
            session_name,
            host,
        } => {
            client
                .profile_terminal_tabs()
                .open_profile_terminal_tab(request(pb::OpenProfileTerminalTabRequest {
                    profile_id: id.into_inner(),
                    session_name: session_name.to_string(),
                    host: host.map(|host| host.to_string()),
                    insert_after: None,
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        TabsCommand::Close {
            id,
            session_names,
            host,
        } => {
            client
                .profile_terminal_tabs()
                .close_profile_terminal_tabs(request(pb::CloseProfileTerminalTabsRequest {
                    profile_id: id.into_inner(),
                    sessions: session_names
                        .iter()
                        .map(|name| pb::HostSessionName {
                            host: host.as_ref().map(ToString::to_string),
                            session_name: name.to_string(),
                        })
                        .collect(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
    };
    Outcome::mutation("Updated profile", id.into_inner(), json_output)
}

/// Names the host only for sessions on another host.
fn tab_json(tab: &mimux_models::ProfileTerminalTab) -> Value {
    let mut entry = json!({
        "project_id": tab.project_id().to_string(),
        "session_name": tab.session().name().to_string(),
    });
    if let Some(host) = tab.session().host() {
        entry["host"] = json!(host.to_string());
    }
    entry
}

fn parse_file_filter(value: &str) -> Result<ProfileFileFilter, String> {
    value
        .parse::<ProfileFileFilter>()
        .map_err(|error| error.to_string())
}

fn profile_output(profile: Option<pb::Profile>) -> Result<Outcome, Error> {
    let profile = profile.ok_or_else(|| Error::Unexpected("Mimux omitted the profile".into()))?;
    Outcome::json(ExitCode::Success, &profile_json(profile)?)
}

fn profile_json(profile: pb::Profile) -> Result<Value, Error> {
    let profile = Profile::try_from(profile).map_err(|error| {
        Error::Unexpected(format!("Mimux returned invalid profile data: {error}"))
    })?;
    Ok(
        json!({"id": *profile.id().as_ref(), "name": profile.name().as_str(),
        "projects": profile.projects().iter().map(|project| project.id().to_string()).collect::<Vec<_>>(),
        "file_filter": profile.file_filter().as_str(),
        "appearance": {"icon": profile.appearance().icon().as_str(), "color": profile.appearance().color().rgb().to_string()},
        "terminal_layout_id": profile.terminal_layout().map(|id| *id.as_ref())}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddJson {
    name: String,
}

impl DecodeJson for pb::CreateProfileRequest {
    type Input = AddJson;
    fn decode(input: AddJson) -> Result<Self, String> {
        Ok(Self {
            profile_name: profile_name(input.name)?.to_string(),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditJson {
    name: Option<String>,
    name_observed: Option<String>,
    projects: Option<Vec<String>>,
    projects_observed: Option<Vec<String>>,
}

fn profile_name(value: String) -> Result<ProfileName, String> {
    ProfileName::try_new(value).map_err(|error| error.to_string())
}

/// A change and what it observed, which come together or not at all.
fn observed_change<Raw, T>(
    field: &str,
    replacement: Option<Raw>,
    observed: Option<Raw>,
    decode: impl Fn(Raw) -> Result<T, String>,
) -> Result<Option<ObservedChange<T>>, String> {
    match (observed, replacement) {
        (None, None) => Ok(None),
        (Some(observed), Some(replacement)) => Ok(Some(ObservedChange {
            observed: decode(observed)?,
            replacement: decode(replacement)?,
        })),
        (Some(_), None) | (None, Some(_)) => {
            Err(format!("{field} and {field}_observed must come together"))
        }
    }
}

fn project_ids(values: Vec<String>) -> Result<Vec<ProjectId>, String> {
    let values = values
        .into_iter()
        .map(|value| crate::cli::parse_project_id(&value))
        .collect::<Result<Vec<_>, _>>()?;
    let mut unique = HashSet::new();
    if values.iter().any(|value| !unique.insert(value)) {
        return Err("project IDs must be unique".into());
    }
    Ok(values)
}

#[derive(Clone, Debug)]
pub(crate) struct ProfileEdit {
    name: Option<ObservedChange<ProfileName>>,
    projects: Option<ObservedChange<Vec<ProjectId>>>,
}

impl DecodeJson for ProfileEdit {
    type Input = EditJson;
    fn decode(input: EditJson) -> Result<Self, String> {
        let name = observed_change("name", input.name, input.name_observed, profile_name)?;
        let projects = observed_change(
            "projects",
            input.projects,
            input.projects_observed,
            project_ids,
        )?;
        if name.is_none() && projects.is_none() {
            return Err("name a change: name or projects, with what was observed".into());
        }
        Ok(Self { name, projects })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MoveJson {
    project_id: String,
    position: u32,
    direction: String,
    adjacent_project_id: String,
}

impl DecodeJson for pb::MoveProfileProjectRequest {
    type Input = MoveJson;
    fn decode(input: MoveJson) -> Result<Self, String> {
        let direction = match input.direction.as_str() {
            "up" => ProjectMoveDirection::Up,
            "down" => ProjectMoveDirection::Down,
            _ => return Err("direction must be up or down".into()),
        };
        Ok(Self {
            profile_id: 0,
            project_id: crate::cli::parse_project_id(&input.project_id)?.to_string(),
            adjacent_project_id: crate::cli::parse_project_id(&input.adjacent_project_id)?
                .to_string(),
            position: input.position,
            direction: i32::from(pb::ProjectMoveDirection::from(direction)),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppearanceJson {
    icon: String,
    color: String,
}

impl AppearanceJson {
    fn decode(self) -> Result<pb::ProfileAppearance, String> {
        ProfileAppearance::try_new(&self.icon, &self.color)
            .map(Into::into)
            .map_err(|error| error.to_string())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppearanceUpdateJson {
    appearance: AppearanceJson,
    appearance_observed: AppearanceJson,
}

impl DecodeJson for pb::UpdateProfileAppearanceRequest {
    type Input = AppearanceUpdateJson;
    fn decode(input: AppearanceUpdateJson) -> Result<Self, String> {
        Ok(Self {
            profile_id: 0,
            appearance: Some(input.appearance.decode()?),
            appearance_observed: Some(input.appearance_observed.decode()?),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutJson {
    terminal_layout_id: Option<i64>,
}

impl LayoutJson {
    fn decode(self) -> Result<pb::ProfileTerminalLayout, String> {
        let id = self
            .terminal_layout_id
            .map(mimux_models::terminal_layout::TerminalLayoutId::try_new)
            .transpose()
            .map_err(|error| error.to_string())?;
        Ok(pb::ProfileTerminalLayout {
            terminal_layout_id: id.map(|id| *id.as_ref()),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayoutUpdateJson {
    terminal_layout: LayoutJson,
    terminal_layout_observed: LayoutJson,
}

impl DecodeJson for pb::UpdateProfileTerminalLayoutRequest {
    type Input = LayoutUpdateJson;
    fn decode(input: LayoutUpdateJson) -> Result<Self, String> {
        Ok(Self {
            profile_id: 0,
            terminal_layout: Some(input.terminal_layout.decode()?),
            terminal_layout_observed: Some(input.terminal_layout_observed.decode()?),
        })
    }
}
