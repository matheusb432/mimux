#![cfg(test)]

//! Drives each gRPC service through the real process and migrated database.

use std::{path::Path, process::Child};

use mimux_wire::pb::{
    AddProfileProjectsRequest, CheckTerminalSessionRequest, CreateProfileRequest,
    CreateProjectTerminalSessionsRequest, CreateTerminalActionRequest, DeleteProfileProjectRequest,
    DeleteProfileRequest, DeleteProjectRequest, DeleteTerminalActionRequest, ErrorDetail,
    ErrorReason, GetActiveProfileRequest, GetCommandPaletteMenuGraphRequest,
    GetProfileFileScopeRequest, GetProfileRequest, GetProjectRequest,
    GetPushNotificationServerKeyRequest, GetTerminalActionPlacementsRequest,
    GetTerminalKeybarRequest, GetUploadFileConstraintsRequest, ListDirectoryRequest,
    ListProfilesRequest, ListProjectsRequest, ListTerminalActionsRequest,
    ListTerminalSessionsRequest, MoveProfileProjectRequest, PauseProjectRequest, ProfileChanges,
    ProfileFileFilter, ProfilePreconditions, ProfileProjectIds, ProjectChanges, ProjectDirectory,
    ProjectMoveDirection, ProjectStatus, ProjectUpdateWarning, ProjectViewableExtensions,
    ReadFileRequest, RegisterPushSubscriptionRequest, ReplaceCommandPaletteMenuGraphRequest,
    ReplaceTerminalActionPlacementsRequest, ReplaceTerminalKeybarRequest, ResumeProjectRequest,
    SearchFilesRequest, SetActiveProfileRequest, SetProfileFileFilterRequest,
    SetProjectAppearanceRequest, StringPatchField, SyntaxTokenClass, TerminalActionAppearance,
    TerminalActionConfiguration, TerminalActionDefinition, TerminalActionPlacement,
    TerminalBuiltInAction, TerminalTextAction, UnregisterPushSubscriptionRequest,
    UpdateProfileRequest, UpdateProjectRequest, UpdateTerminalActionRequest, UploadFileRequest,
    file_service_client::FileServiceClient, list_directory_request,
    profile_service_client::ProfileServiceClient, project_service_client::ProjectServiceClient,
    push_notification_service_client::PushNotificationServiceClient, search_files_request,
    string_patch_field, terminal_action_definition,
    terminal_action_service_client::TerminalActionServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};
use prost::Message as _;
use prost_types::FieldMask;
use support::Channel;
use tonic::{Code, Status};

use crate::support;

fn spawn_hermetic_server(port: u16, home: &Path, workspace: &Path) -> Child {
    support::migrate_data_home(&workspace.join(".run/dev-state/data"));
    support::server_command(workspace, &[])
        .args([
            "--hermetic",
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

async fn connect(port: u16) -> Channel {
    support::connect(port).await
}

fn detail(status: &Status) -> ErrorDetail {
    ErrorDetail::decode(status.details()).unwrap()
}

fn numbered_project_id(index: usize) -> String {
    let first = char::from(b'A' + u8::try_from(index / 26).unwrap());
    let second = char::from(b'A' + u8::try_from(index % 26).unwrap());
    format!("P{first}{second}")
}

fn text_configuration(
    label: Option<&str>,
    text: &str,
    submit: bool,
) -> TerminalActionConfiguration {
    TerminalActionConfiguration {
        appearance: Some(TerminalActionAppearance {
            label: label.map(str::to_owned),
            icon: "text-cursor-input".to_owned(),
            color: None,
        }),
        definition: Some(TerminalActionDefinition {
            value: Some(terminal_action_definition::Value::Text(
                TerminalTextAction {
                    text: text.to_owned(),
                    submit,
                },
            )),
        }),
    }
}

async fn built_in_action(
    client: &mut TerminalActionServiceClient<Channel>,
    behavior: TerminalBuiltInAction,
) -> mimux_wire::pb::TerminalAction {
    client
        .list_terminal_actions(ListTerminalActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions
        .into_iter()
        .find(|action| {
            action
                .configuration
                .as_ref()
                .and_then(|configuration| configuration.definition.as_ref())
                .and_then(|definition| definition.value.as_ref())
                == Some(&terminal_action_definition::Value::BuiltIn(behavior.into()))
        })
        .unwrap()
}

mod catalog_changes;
mod feed_reopening;
mod files;
mod profile_workspace;
mod profiles;
mod project_uploads;
mod projects;
mod push_subscriptions;
mod service_coverage;
mod terminal_actions;
mod terminal_controls;
mod terminal_layouts;
