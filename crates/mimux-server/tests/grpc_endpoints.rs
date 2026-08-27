#![cfg(test)]

//! Drives each gRPC service through the real process and migrated database.

use std::{
    path::Path,
    process::{Child, Command},
};

use mimux_wire::v1::{
    AddProfileProjectsRequest, CheckTerminalSessionRequest, CommandPaletteActionConfiguration,
    CommandPaletteActionDefinition, CreateCommandPaletteActionRequest, CreateProfileRequest,
    CreateProjectMuxSessionRequest, CreateProjectRequest, DeleteCommandPaletteActionRequest,
    DeleteProfileProjectRequest, DeleteProfileRequest, DeleteProjectRequest, DisableProjectRequest,
    EnableProjectRequest, ErrorDetail, ErrorReason, GetFileListingRequest,
    GetProfileCommandPaletteRequest, GetProjectRequest, GetUploadFileConstraintsRequest,
    ListCommandPaletteActionsRequest, ListProfilesRequest, ListProjectMuxSessionsRequest,
    ListProjectsRequest, MoveProfileProjectRequest, ProfileFileFilter, ProjectChanges,
    ProjectMoveDirection, ProjectStatus, ReadFileRequest, ReplaceProfileCommandPaletteRequest,
    SetActiveProfileRequest, SetProfileFileFilterRequest, SetProjectAppearanceRequest,
    UpdateCommandPaletteActionRequest, UpdateProjectRequest, UploadFileRequest,
    command_palette_action_definition, command_palette_service_client::CommandPaletteServiceClient,
    file_listing, file_service_client::FileServiceClient,
    profile_service_client::ProfileServiceClient, project_service_client::ProjectServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};
use prost::Message as _;
use prost_types::FieldMask;
use tonic::{Code, Status, transport::Channel};

mod support;

fn spawn_hermetic_server(port: u16, home: &Path, workspace: &Path) -> Child {
    support::migrate_data_home(&workspace.join(".run/dev-state/data"));
    Command::new(env!("CARGO_BIN_EXE_mimux-server"))
        .args([
            "--hermetic",
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
        ])
        .env("HOME", home)
        .current_dir(workspace)
        .spawn()
        .expect("spawn hermetic mimux-server")
}

async fn connect(port: u16) -> Channel {
    tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
        .expect("valid gRPC endpoint")
        .connect()
        .await
        .expect("connect gRPC channel")
}

fn detail(status: &Status) -> ErrorDetail {
    ErrorDetail::decode(status.details()).expect("decode typed gRPC error detail")
}

fn text_configuration(label: &str, text: &str) -> CommandPaletteActionConfiguration {
    CommandPaletteActionConfiguration {
        label: label.to_owned(),
        icon: "text-cursor-input".to_owned(),
        definition: Some(CommandPaletteActionDefinition {
            value: Some(command_palette_action_definition::Value::Text(
                text.to_owned(),
            )),
        }),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one process scenario exercises every generated application RPC in dependency order"
)]
async fn generated_clients_cover_all_application_services_and_rest_is_retired() {
    let home = tempfile::tempdir().expect("temporary HOME");
    let workspace = tempfile::tempdir().expect("temporary server workspace");
    let upload_directory = home.path().join("uploads");
    std::fs::create_dir(&upload_directory).expect("create upload directory");
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;

    let mut files = FileServiceClient::new(channel.clone())
        .max_decoding_message_size(101 * 1024 * 1024)
        .max_encoding_message_size(101 * 1024 * 1024);
    let constraints = files
        .get_upload_file_constraints(GetUploadFileConstraintsRequest {})
        .await
        .expect("load upload constraints")
        .into_inner();
    assert!(
        constraints
            .extensions_allowed
            .iter()
            .any(|value| value == "txt")
    );
    let uploaded = files
        .upload_file(UploadFileRequest {
            directory_path: upload_directory.to_string_lossy().into_owned(),
            file_name: "notes.txt".to_owned(),
            data: b"gRPC file body".to_vec(),
        })
        .await
        .expect("upload file")
        .into_inner();
    assert_eq!(uploaded.size_bytes, 14);
    let read = files
        .read_file(ReadFileRequest {
            path: uploaded.path,
        })
        .await
        .expect("read uploaded file")
        .into_inner();
    assert_eq!(read.data, b"gRPC file body");
    let listing = files
        .get_file_listing(GetFileListingRequest {
            path: Some(upload_directory.to_string_lossy().into_owned()),
        })
        .await
        .expect("list upload directory")
        .into_inner()
        .listing
        .expect("listing payload")
        .value
        .expect("listing variant");
    let file_listing::Value::Directory(listing) = listing else {
        panic!("explicit path must return a directory listing");
    };
    assert_eq!(listing.entries.len(), 1);
    let relative_path = files
        .read_file(ReadFileRequest {
            path: "notes.txt".to_owned(),
        })
        .await
        .expect_err("relative file path must fail");
    assert_eq!(relative_path.code(), Code::InvalidArgument);
    assert_eq!(
        detail(&relative_path).reason(),
        ErrorReason::PathMustBeAbsolute
    );

    let mut projects = ProjectServiceClient::new(channel.clone());
    for (project_id, display_name, directory, mux_session_name, color) in [
        ("ONE", "one", home.path().join("one"), "one", None),
        (
            "TWO",
            "two",
            home.path().join("two"),
            "two",
            Some("#123456"),
        ),
    ] {
        projects
            .create_project(CreateProjectRequest {
                project_id: project_id.to_owned(),
                display_name: display_name.to_owned(),
                directory: directory.to_string_lossy().into_owned(),
                mux_session_name: mux_session_name.to_owned(),
                color: color.map(str::to_owned),
            })
            .await
            .expect("create project");
    }
    let duplicate = projects
        .create_project(CreateProjectRequest {
            project_id: "ONE".to_owned(),
            display_name: "duplicate".to_owned(),
            directory: "/projects/duplicate".to_owned(),
            mux_session_name: "duplicate".to_owned(),
            color: None,
        })
        .await
        .expect_err("duplicate project identity must fail");
    assert_eq!(duplicate.code(), Code::AlreadyExists);
    assert_eq!(
        detail(&duplicate).reason(),
        ErrorReason::ProjectMetadataConflict
    );
    projects
        .update_project(UpdateProjectRequest {
            project_id: "ONE".to_owned(),
            changes: Some(ProjectChanges {
                display_name: "one project".to_owned(),
                directory: String::new(),
                mux_session_name: String::new(),
                color: Some("#abcdef".to_owned()),
            }),
            update_mask: Some(FieldMask {
                paths: vec!["display_name".to_owned(), "color".to_owned()],
            }),
        })
        .await
        .expect("update selected project fields");
    let project = projects
        .get_project(GetProjectRequest {
            project_id: "ONE".to_owned(),
        })
        .await
        .expect("get project")
        .into_inner()
        .project
        .expect("project payload");
    assert_eq!(project.display_name, "one project");
    assert_eq!(project.color.as_deref(), Some("#abcdef"));
    let empty_mask = projects
        .update_project(UpdateProjectRequest {
            project_id: "ONE".to_owned(),
            changes: Some(ProjectChanges::default()),
            update_mask: Some(FieldMask { paths: Vec::new() }),
        })
        .await
        .expect_err("empty update mask must fail");
    assert_eq!(empty_mask.code(), Code::InvalidArgument);

    let mut profiles = ProfileServiceClient::new(channel.clone());
    profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .expect("create profile");
    let duplicate = profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .expect_err("duplicate profile must fail");
    assert_eq!(duplicate.code(), Code::AlreadyExists);
    assert_eq!(
        detail(&duplicate).reason(),
        ErrorReason::ProfileAlreadyExists
    );
    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_name: "work".to_owned(),
            project_ids: vec!["ONE".to_owned(), "TWO".to_owned()],
        })
        .await
        .expect("add profile projects");
    profiles
        .set_active_profile(SetActiveProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .expect("activate profile");
    profiles
        .set_profile_file_filter(SetProfileFileFilterRequest {
            profile_name: "work".to_owned(),
            file_filter: ProfileFileFilter::AllFiles.into(),
        })
        .await
        .expect("set profile file filter");
    profiles
        .move_profile_project(MoveProfileProjectRequest {
            profile_name: "work".to_owned(),
            project_id: "TWO".to_owned(),
            position: 1,
            direction: ProjectMoveDirection::Up.into(),
            adjacent_project_id: "ONE".to_owned(),
        })
        .await
        .expect("move profile project");
    let listed_profiles = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .expect("list profiles")
        .into_inner();
    assert_eq!(listed_profiles.active_profile_name.as_deref(), Some("work"));
    assert_eq!(listed_profiles.profiles.len(), 1);

    let listed_projects = projects
        .list_projects(ListProjectsRequest {})
        .await
        .expect("list projects")
        .into_inner()
        .projects;
    assert_eq!(
        listed_projects
            .iter()
            .map(|project| project.id.as_str())
            .collect::<Vec<_>>(),
        ["ONE", "TWO"]
    );
    projects
        .set_project_appearance(SetProjectAppearanceRequest {
            project_id: "ONE".to_owned(),
            icon: "folder-heart".to_owned(),
            color_override: Some("#123456".to_owned()),
        })
        .await
        .expect("set profile project appearance");
    let appearance = projects
        .list_projects(ListProjectsRequest {})
        .await
        .expect("list projects after setting appearance")
        .into_inner()
        .projects
        .into_iter()
        .find(|project| project.id == "ONE")
        .and_then(|project| project.appearance)
        .expect("project appearance");
    assert_eq!(appearance.icon, "folder-heart");
    assert_eq!(appearance.color, "#123456");
    assert_eq!(appearance.color_override.as_deref(), Some("#123456"));
    projects
        .disable_project(DisableProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .expect("disable project");
    let already_disabled = projects
        .disable_project(DisableProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .expect_err("strict duplicate disable must fail");
    assert_eq!(already_disabled.code(), Code::FailedPrecondition);
    let enabled_profile_ids = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .expect("list profile without disabled project")
        .into_inner()
        .profiles[0]
        .projects
        .iter()
        .map(|project| project.project_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(enabled_profile_ids, ["ONE"]);
    projects
        .enable_project(EnableProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .expect("enable project");
    let reordered_profile_ids = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .expect("list profile after project enable")
        .into_inner()
        .profiles[0]
        .projects
        .iter()
        .map(|project| project.project_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(reordered_profile_ids, ["ONE", "TWO"]);

    let mut command_palette = CommandPaletteServiceClient::new(channel.clone());
    let initial_action_count = command_palette
        .list_command_palette_actions(ListCommandPaletteActionsRequest {})
        .await
        .expect("list command palette actions")
        .into_inner()
        .actions
        .len();
    let action = command_palette
        .create_command_palette_action(CreateCommandPaletteActionRequest {
            configuration: Some(text_configuration("Insert pwd", "pwd")),
        })
        .await
        .expect("create command palette action")
        .into_inner()
        .action
        .expect("created action");
    let action_id = action.command_palette_action_id;
    let actions = command_palette
        .list_command_palette_actions(ListCommandPaletteActionsRequest {})
        .await
        .expect("list command palette actions after creation")
        .into_inner()
        .actions;
    assert_eq!(actions.len(), initial_action_count + 1);
    assert!(
        actions
            .iter()
            .any(|action| action.command_palette_action_id == action_id)
    );
    command_palette
        .update_command_palette_action(UpdateCommandPaletteActionRequest {
            command_palette_action_id: action_id,
            configuration: Some(text_configuration("Insert ls", "ls")),
        })
        .await
        .expect("update command palette action");
    let profile_palette = command_palette
        .get_profile_command_palette(GetProfileCommandPaletteRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .expect("get profile command palette")
        .into_inner()
        .command_palette
        .expect("profile command palette");
    command_palette
        .replace_profile_command_palette(ReplaceProfileCommandPaletteRequest {
            profile_name: "work".to_owned(),
            root_command_palette_menu_id: profile_palette.root_command_palette_menu_id,
            menus: profile_palette.menus,
        })
        .await
        .expect("replace profile command palette");
    command_palette
        .delete_command_palette_action(DeleteCommandPaletteActionRequest {
            command_palette_action_id: action_id,
        })
        .await
        .expect("delete command palette action");

    let project_sessions = projects
        .list_project_mux_sessions(ListProjectMuxSessionsRequest {})
        .await
        .expect("list hermetic project sessions")
        .into_inner()
        .projects;
    assert_eq!(project_sessions.len(), 2);
    let missing_project = projects
        .create_project_mux_session(CreateProjectMuxSessionRequest {
            project_id: "MISS".to_owned(),
            session_name: "missing".to_owned(),
        })
        .await
        .expect_err("missing project session must not be created");
    assert_eq!(missing_project.code(), Code::NotFound);
    assert_eq!(
        detail(&missing_project).reason(),
        ErrorReason::ProjectNotFound
    );
    let unavailable_project_mux = projects
        .create_project_mux_session(CreateProjectMuxSessionRequest {
            project_id: "ONE".to_owned(),
            session_name: "one".to_owned(),
        })
        .await
        .expect_err("hermetic project tmux creation must be unavailable");
    assert_eq!(unavailable_project_mux.code(), Code::Unavailable);
    assert_eq!(
        detail(&unavailable_project_mux).reason(),
        ErrorReason::TerminalUnavailable
    );
    let mut terminal = TerminalSessionServiceClient::new(channel);
    let unavailable = terminal
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "work".to_owned(),
        })
        .await
        .expect_err("hermetic terminal inspection must be unavailable");
    assert_eq!(unavailable.code(), Code::Unavailable);
    assert_eq!(
        detail(&unavailable).reason(),
        ErrorReason::TerminalUnavailable
    );

    let rest = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{}/profiles", server.port()))
        .header("accept", "application/json")
        .send()
        .await
        .expect("probe retired REST route");
    assert_eq!(rest.status(), reqwest::StatusCode::NOT_FOUND);

    let channel = connect(server.port()).await;
    let mut profiles = ProfileServiceClient::new(channel.clone());
    profiles
        .delete_profile_project(DeleteProfileProjectRequest {
            profile_name: "work".to_owned(),
            project_id: "ONE".to_owned(),
        })
        .await
        .expect("delete profile project");
    profiles
        .delete_profile(DeleteProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .expect("delete profile");
    let mut projects = ProjectServiceClient::new(channel);
    for project_id in ["ONE", "TWO"] {
        projects
            .delete_project(DeleteProjectRequest {
                project_id: project_id.to_owned(),
            })
            .await
            .expect("delete project");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn project_catalog_persists_across_server_restarts() {
    let home = tempfile::tempdir().expect("temporary HOME");
    let workspace = tempfile::tempdir().expect("temporary server workspace");
    {
        let server = support::spawn_on_free_port(|port| {
            spawn_hermetic_server(port, home.path(), workspace.path())
        });
        let mut projects = ProjectServiceClient::new(connect(server.port()).await);
        for (project_id, display_name, directory, mux_session_name, color) in [
            (
                "ZED",
                "zed-config",
                "/h/projects/zed-cfg",
                "zed_work",
                Some("#123456"),
            ),
            ("LOM", "loom", "/h/projects/loom", "loom_tools", None),
        ] {
            projects
                .create_project(CreateProjectRequest {
                    project_id: project_id.to_owned(),
                    display_name: display_name.to_owned(),
                    directory: directory.to_owned(),
                    mux_session_name: mux_session_name.to_owned(),
                    color: color.map(str::to_owned),
                })
                .await
                .expect("create persisted project");
        }
    }

    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let response = ProjectServiceClient::new(connect(server.port()).await)
        .list_projects(ListProjectsRequest {})
        .await
        .expect("list persisted projects")
        .into_inner();

    assert_eq!(
        response
            .projects
            .iter()
            .map(|project| project.id.as_str())
            .collect::<Vec<_>>(),
        ["LOM", "ZED"]
    );
    assert_eq!(response.projects[0].directory, "/h/projects/loom");
    assert_eq!(response.projects[0].color, None);
    assert_eq!(response.projects[1].color.as_deref(), Some("#123456"));
    assert!(
        response
            .projects
            .iter()
            .all(|project| project.status == i32::from(ProjectStatus::Enabled))
    );
}
