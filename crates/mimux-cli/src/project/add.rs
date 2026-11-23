use std::str::FromStr;

use clap::Args;
use mimux_client::{MimuxClient, request};
use mimux_models::{
    NewProject, ProfileId, ProjectAffiliation, ProjectBuildDelivery, ProjectColor, ProjectFileIgnoreMode,
    ProjectGitRemote, ProjectGroups, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    ProjectPushNotifications, ProjectStatus, ViewableFileExtensions,
    project::{
        quick_read::ProjectQuickReadMode,
        upload_directory::{ProjectUploadDirectory, ProjectUploadDirectoryKind},
    },
    terminal_layout::{ProjectTerminalLayout, TerminalLayoutId},
};
use mimux_wire::pb::CreateProjectRequest;
use serde::Deserialize;

use super::mutation_output;
use crate::{error::Error, output::Outcome, rpc};

#[derive(Debug, Args)]
#[command(after_long_help = r#"Example:
  mimux project add '{"id":"MUX","display_name":"Mimux","directory":"/srv/mimux","mux_session_name":"mimux"}'

Optional fields: color, viewable_extensions, quick_read_mode, file_ignore_mode, upload_directory,
push_notifications, terminal_layout, git_remote, affiliation ("personal" or "work"), groups,
include_in_full_export, build_delivery ("on" or "off"), profile_id.

Defaults: md extensions, gitignore filtering, .mimux/uploaded uploads,
device push setting, user terminal layout, no git remote, personal, no groups,
included in full exports, build delivery on, and no profile membership."#)]
pub(crate) struct Arguments {
    /// Emit the project ID and active state as JSON.
    #[arg(long)]
    json: bool,
    /// One JSON object describing the project.
    #[arg(value_name = "JSON_PAYLOAD")]
    payload: ProjectAddPayload,
}

/// The validated `project add` object: the project to create and its optional profile.
#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "ProjectAddJson")]
struct ProjectAddPayload {
    project: NewProject,
    profile_id: Option<ProfileId>,
}

impl FromStr for ProjectAddPayload {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if !value.trim_start().starts_with('{') {
            return Err("project add JSON must be one object".to_owned());
        }
        serde_json::from_str(value).map_err(|error| format!("project add JSON is invalid: {error}"))
    }
}

/// The raw `project add` object; omitted optional fields keep [`NewProject::new`]'s defaults.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectAddJson {
    id: String,
    display_name: String,
    directory: String,
    mux_session_name: String,
    color: Option<String>,
    viewable_extensions: Option<Vec<String>>,
    quick_read_mode: Option<String>,
    file_ignore_mode: Option<String>,
    upload_directory: Option<UploadDirectoryJson>,
    push_notifications: Option<String>,
    terminal_layout: Option<TerminalLayoutJson>,
    git_remote: Option<String>,
    affiliation: Option<String>,
    groups: Option<Vec<String>>,
    include_in_full_export: Option<bool>,
    build_delivery: Option<String>,
    profile_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UploadDirectoryJson {
    pub(super) kind: String,
    pub(super) path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TerminalLayoutJson {
    pub(super) terminal_layout_id: Option<i64>,
}

impl TryFrom<ProjectAddJson> for ProjectAddPayload {
    type Error = String;

    fn try_from(json: ProjectAddJson) -> Result<Self, Self::Error> {
        let mut project = NewProject::new(
            ProjectId::try_new(json.id)
                .map_err(|_| "id must contain 2–4 ASCII letters".to_owned())?,
            ProjectName::try_new(json.display_name)
                .map_err(|error| format!("invalid display_name: {error}"))?,
            ProjectPath::try_new(json.directory.into())
                .map_err(|error| format!("invalid directory: {error}"))?,
            ProjectMuxSessionName::try_new(json.mux_session_name)
                .map_err(|error| format!("invalid mux_session_name: {error}"))?,
        );
        if let Some(color) = json.color {
            project.color = Some(
                ProjectColor::try_new(&color).map_err(|error| format!("invalid color: {error}"))?,
            );
        }
        if let Some(extensions) = json.viewable_extensions {
            project.viewable_extensions = ViewableFileExtensions::try_new(extensions)
                .map_err(|error| format!("invalid viewable_extensions: {error}"))?;
        }
        if let Some(mode) = json.quick_read_mode {
            project.quick_read_mode = ProjectQuickReadMode::try_from(mode.as_str())
                .map_err(|error| format!("invalid quick_read_mode: {error}"))?;
        }
        if let Some(mode) = json.file_ignore_mode {
            project.file_ignore_mode = ProjectFileIgnoreMode::try_from(mode.as_str())
                .map_err(|error| format!("invalid file_ignore_mode: {error}"))?;
        }
        if let Some(directory) = json.upload_directory {
            let kind = ProjectUploadDirectoryKind::try_from(directory.kind.as_str())
                .map_err(|error| format!("invalid upload_directory.kind: {error}"))?;
            project.upload_directory = ProjectUploadDirectory::try_new(kind, directory.path)
                .map_err(|error| format!("invalid upload_directory.path: {error}"))?;
        }
        if let Some(setting) = json.push_notifications {
            project.push_notifications = ProjectPushNotifications::try_from(setting.as_str())
                .map_err(|error| format!("invalid push_notifications: {error}"))?;
        }
        if let Some(TerminalLayoutJson {
            terminal_layout_id: Some(id),
        }) = json.terminal_layout
        {
            project.terminal_layout = ProjectTerminalLayout::selected(
                TerminalLayoutId::try_new(id)
                    .map_err(|error| format!("invalid terminal_layout_id: {error}"))?,
            );
        }
        if let Some(remote) = json.git_remote {
            project.git_remote = Some(
                ProjectGitRemote::try_new(remote)
                    .map_err(|error| format!("invalid git_remote: {error}"))?,
            );
        }
        if let Some(affiliation) = json.affiliation {
            project.affiliation = ProjectAffiliation::try_from(affiliation.as_str())
                .map_err(|error| format!("invalid affiliation: {error}"))?;
        }
        if let Some(groups) = json.groups {
            project.groups = ProjectGroups::try_new(groups)
                .map_err(|error| format!("invalid groups: {error}"))?;
        }
        if let Some(include) = json.include_in_full_export {
            project.include_in_full_export = include;
        }
        if let Some(delivery) = json.build_delivery {
            project.build_delivery = ProjectBuildDelivery::try_from(delivery.as_str())
                .map_err(|error| format!("invalid build_delivery: {error}"))?;
        }
        let profile_id = json
            .profile_id
            .map(ProfileId::try_new)
            .transpose()
            .map_err(|error| format!("invalid profile_id: {error}"))?;
        Ok(Self {
            project,
            profile_id,
        })
    }
}

pub(super) async fn run(client: &MimuxClient, arguments: Arguments) -> Result<Outcome, Error> {
    let ProjectAddPayload {
        project,
        profile_id,
    } = arguments.payload;
    client
        .projects()
        .create_project(request(CreateProjectRequest {
            project: Some((&project).into()),
            profile_id: profile_id.map(|id| *id.as_ref()),
        }))
        .await
        .map_err(|status| rpc::error(&status))?;
    mutation_output("Added", ProjectStatus::Active, &project.id, arguments.json)
}
