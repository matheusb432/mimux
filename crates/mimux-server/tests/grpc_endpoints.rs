#![cfg(test)]

//! Drives each gRPC service through the real process and migrated database.

use std::{
    path::Path,
    process::{Child, Command},
};

use mimux_wire::v1::{
    AddProfileProjectsRequest, CheckTerminalSessionRequest, CommandPaletteActionConfiguration,
    CommandPaletteActionDefinition, CommandPaletteActionPlacement,
    CreateCommandPaletteActionRequest, CreateProfileRequest, CreateProjectRequest,
    CreateProjectTerminalSessionsRequest, DeleteCommandPaletteActionRequest,
    DeleteProfileProjectRequest, DeleteProfileRequest, DeleteProjectRequest, DisableProjectRequest,
    EnableProjectRequest, ErrorDetail, ErrorReason, GetActiveProfileRequest,
    GetCommandPaletteActionPlacementsRequest, GetProfileCommandPaletteRequest,
    GetProfileFileScopeRequest, GetProfileKeybarRequest, GetProfileRequest, GetProjectRequest,
    GetUploadFileConstraintsRequest, ListCommandPaletteActionsRequest, ListDirectoryRequest,
    ListProfilesRequest, ListProjectsRequest, ListTerminalSessionsRequest,
    MoveProfileProjectRequest, ProfileChanges, ProfileFileFilter, ProfilePreconditions,
    ProfileProjectIds, ProjectChanges, ProjectDirectory, ProjectMoveDirection, ProjectStatus,
    ReadFileRequest, ReplaceCommandPaletteActionPlacementsRequest,
    ReplaceProfileCommandPaletteRequest, ReplaceProfileKeybarRequest, SearchFilesRequest,
    SetActiveProfileRequest, SetProfileFileFilterRequest, SetProjectAppearanceRequest,
    TerminalActionTarget, TerminalBuiltInAction, UpdateCommandPaletteActionRequest,
    UpdateProfileRequest, UpdateProjectRequest, UploadFileRequest,
    command_palette_action_definition, command_palette_service_client::CommandPaletteServiceClient,
    file_service_client::FileServiceClient, list_directory_request,
    profile_service_client::ProfileServiceClient, project_service_client::ProjectServiceClient,
    search_files_request, terminal_action_target,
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
        .unwrap()
}

async fn connect(port: u16) -> Channel {
    tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
        .unwrap()
        .connect()
        .await
        .unwrap()
}

fn detail(status: &Status) -> ErrorDetail {
    ErrorDetail::decode(status.details()).unwrap()
}

fn text_configuration(
    label: Option<&str>,
    text: &str,
    submit: bool,
) -> CommandPaletteActionConfiguration {
    CommandPaletteActionConfiguration {
        label: label.map(str::to_owned),
        icon: "text-cursor-input".to_owned(),
        color_override: None,
        definition: Some(CommandPaletteActionDefinition {
            value: Some(command_palette_action_definition::Value::Text(
                text.to_owned(),
            )),
            submit,
        }),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn action_colors_persist_across_restart_and_can_be_changed_or_cleared() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = CommandPaletteServiceClient::new(connect(server.port()).await);
    let mut configuration = text_configuration(Some("Colored action"), "pwd", false);
    configuration.color_override = Some(" #A0DD72 ".to_owned());
    let action_id = client
        .create_command_palette_action(CreateCommandPaletteActionRequest {
            configuration: Some(configuration.clone()),
        })
        .await
        .unwrap()
        .into_inner()
        .command_palette_action_id;
    drop(client);
    drop(server);

    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = CommandPaletteServiceClient::new(connect(server.port()).await);
    for expected in [Some("#a0dd72"), Some("#39a89f"), None] {
        if expected != Some("#a0dd72") {
            configuration.color_override = expected.map(str::to_owned);
            client
                .update_command_palette_action(UpdateCommandPaletteActionRequest {
                    command_palette_action_id: action_id,
                    configuration: Some(configuration.clone()),
                })
                .await
                .unwrap();
        }
        let actions = client
            .list_command_palette_actions(ListCommandPaletteActionsRequest {})
            .await
            .unwrap()
            .into_inner()
            .actions;
        let saved = actions
            .into_iter()
            .find(|action| action.command_palette_action_id == action_id)
            .unwrap()
            .configuration
            .unwrap();
        assert_eq!(saved.color_override.as_deref(), expected);
        assert_eq!(saved.icon, configuration.icon);
        assert_eq!(saved.definition, configuration.definition);
    }

    for color in ["orange", "#abcd", "#gg0000", ""] {
        configuration.color_override = Some(color.to_owned());
        let status = client
            .update_command_palette_action(UpdateCommandPaletteActionRequest {
                command_palette_action_id: action_id,
                configuration: Some(configuration.clone()),
            })
            .await
            .unwrap_err();
        assert_eq!(status.code(), Code::InvalidArgument);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one process scenario exercises every generated application RPC in dependency order"
)]
async fn generated_clients_cover_all_application_services_and_rest_is_retired() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let upload_directory = home.path().join("uploads");
    std::fs::create_dir(&upload_directory).unwrap();
    let project_one_directory = home.path().join("one");
    std::fs::create_dir(&project_one_directory).unwrap();
    std::fs::create_dir(project_one_directory.join(".git")).unwrap();
    std::fs::create_dir(project_one_directory.join("target")).unwrap();
    std::fs::create_dir(project_one_directory.join("source")).unwrap();
    std::fs::write(project_one_directory.join(".gitignore"), "target/\n*.log\n").unwrap();
    std::fs::write(project_one_directory.join("source/.gitignore"), "*.tmp\n").unwrap();
    std::fs::write(project_one_directory.join("source/hidden.tmp"), "ignored\n").unwrap();
    std::fs::write(project_one_directory.join("debug.log"), "ignored\n").unwrap();
    std::fs::write(project_one_directory.join("visible.rs"), "visible\n").unwrap();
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
        .unwrap()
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
        .unwrap()
        .into_inner();
    assert_eq!(uploaded.size_bytes, 14);
    let read = files
        .read_file(ReadFileRequest {
            path: uploaded.path,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(read.data, b"gRPC file body");
    let listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(
                upload_directory.to_string_lossy().into_owned(),
            )),
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries.len(), 1);
    let relative_path = files
        .read_file(ReadFileRequest {
            path: "notes.txt".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(relative_path.code(), Code::InvalidArgument);
    assert_eq!(
        detail(&relative_path).reason(),
        ErrorReason::PathMustBeAbsolute
    );

    let mut projects = ProjectServiceClient::new(channel.clone());
    for (project_id, display_name, directory, mux_session_name, color, viewable_extensions) in [
        (
            "ONE",
            "one",
            home.path().join("one"),
            "one",
            None,
            vec!["md".to_owned()],
        ),
        (
            "TWO",
            "two",
            home.path().join("two"),
            "two",
            Some("#123456"),
            Vec::new(),
        ),
    ] {
        projects
            .create_project(CreateProjectRequest {
                project_id: project_id.to_owned(),
                display_name: display_name.to_owned(),
                directory: directory.to_string_lossy().into_owned(),
                mux_session_name: mux_session_name.to_owned(),
                color: color.map(str::to_owned),
                viewable_extensions,
                file_ignore_mode: mimux_wire::v1::ProjectFileIgnoreMode::GitIgnore.into(),
            })
            .await
            .unwrap();
    }
    let project_without_quick_reads = projects
        .get_project(GetProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .project
        .unwrap();
    assert!(project_without_quick_reads.viewable_extensions.is_empty());
    let filtered_listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::Project(
                mimux_wire::v1::ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                },
            )),
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    let filtered_names = filtered_listing
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>();
    assert!(!filtered_names.contains(&".git"));
    assert!(!filtered_names.contains(&"target"));
    assert!(!filtered_names.contains(&"debug.log"));
    assert!(filtered_names.contains(&"visible.rs"));
    let recursive = files
        .search_files(SearchFilesRequest {
            query: "VIS RS".to_owned(),
            target: Some(search_files_request::Target::Project(ProjectDirectory {
                project_id: "ONE".to_owned(),
                path: project_one_directory.to_string_lossy().into_owned(),
            })),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(recursive.entries.len(), 1);
    assert_eq!(recursive.entries[0].name, "visible.rs");
    assert_eq!(recursive.entries[0].project_id.as_deref(), Some("ONE"));
    assert!(recursive.incomplete_reasons.is_empty());
    for ignored_query in ["target", "hidden"] {
        let ignored = files
            .search_files(SearchFilesRequest {
                query: ignored_query.to_owned(),
                target: Some(search_files_request::Target::Project(ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                })),
            })
            .await
            .unwrap()
            .into_inner();
        assert!(ignored.entries.is_empty());
        assert!(ignored.incomplete_reasons.is_empty());
    }
    let blank_search = files
        .search_files(SearchFilesRequest {
            query: "   ".to_owned(),
            target: Some(search_files_request::Target::Home(
                mimux_wire::v1::HomeDirectory {},
            )),
        })
        .await
        .unwrap_err();
    assert_eq!(blank_search.code(), Code::InvalidArgument);
    let absolute_listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(
                project_one_directory.to_string_lossy().into_owned(),
            )),
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert!(
        absolute_listing
            .entries
            .iter()
            .any(|entry| entry.name == "debug.log")
    );
    let duplicate = projects
        .create_project(CreateProjectRequest {
            project_id: "ONE".to_owned(),
            display_name: "duplicate".to_owned(),
            directory: "/projects/duplicate".to_owned(),
            mux_session_name: "duplicate".to_owned(),
            color: None,
            viewable_extensions: vec!["md".to_owned()],
            file_ignore_mode: mimux_wire::v1::ProjectFileIgnoreMode::GitIgnore.into(),
        })
        .await
        .unwrap_err();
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
                viewable_extensions: vec!["md".to_owned(), "rs".to_owned()],
                file_ignore_mode: mimux_wire::v1::ProjectFileIgnoreMode::ShowAll.into(),
            }),
            update_mask: Some(FieldMask {
                paths: vec![
                    "display_name".to_owned(),
                    "color".to_owned(),
                    "viewable_extensions".to_owned(),
                    "file_ignore_mode".to_owned(),
                ],
            }),
        })
        .await
        .unwrap();
    let project = projects
        .get_project(GetProjectRequest {
            project_id: "ONE".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .project
        .unwrap();
    assert_eq!(project.display_name, "one project");
    assert_eq!(project.color.as_deref(), Some("#abcdef"));
    assert_eq!(project.viewable_extensions, ["md", "rs"]);
    assert_eq!(
        project.file_ignore_mode,
        mimux_wire::v1::ProjectFileIgnoreMode::ShowAll as i32
    );
    let unfiltered_project_listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::Project(
                mimux_wire::v1::ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                },
            )),
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert!(
        unfiltered_project_listing
            .entries
            .iter()
            .any(|entry| entry.name == ".git")
    );
    assert!(
        unfiltered_project_listing
            .entries
            .iter()
            .any(|entry| entry.name == "debug.log")
    );
    let empty_mask = projects
        .update_project(UpdateProjectRequest {
            project_id: "ONE".to_owned(),
            changes: Some(ProjectChanges::default()),
            update_mask: Some(FieldMask { paths: Vec::new() }),
        })
        .await
        .unwrap_err();
    assert_eq!(empty_mask.code(), Code::InvalidArgument);

    let mut profiles = ProfileServiceClient::new(channel.clone());
    let profile_id = profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    let duplicate = profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(duplicate.code(), Code::AlreadyExists);
    assert_eq!(
        detail(&duplicate).reason(),
        ErrorReason::ProfileAlreadyExists
    );
    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["ONE".to_owned(), "TWO".to_owned()],
        })
        .await
        .unwrap();
    profiles
        .set_active_profile(SetActiveProfileRequest { profile_id })
        .await
        .unwrap();
    let profile_file_scope = files
        .get_profile_file_scope(GetProfileFileScopeRequest { profile_id })
        .await
        .unwrap()
        .into_inner()
        .scope
        .unwrap();
    assert!(profile_file_scope.value.is_some());
    profiles
        .set_profile_file_filter(SetProfileFileFilterRequest {
            profile_id,
            file_filter: ProfileFileFilter::AllFiles.into(),
        })
        .await
        .unwrap();
    profiles
        .move_profile_project(MoveProfileProjectRequest {
            profile_id,
            project_id: "TWO".to_owned(),
            position: 1,
            direction: ProjectMoveDirection::Up.into(),
            adjacent_project_id: "ONE".to_owned(),
        })
        .await
        .unwrap();
    profiles
        .update_profile(UpdateProfileRequest {
            profile_id,
            changes: Some(ProfileChanges {
                projects: Some(ProfileProjectIds {
                    project_ids: vec!["ONE".to_owned(), "TWO".to_owned()],
                }),
            }),
            update_mask: Some(FieldMask {
                paths: vec!["projects".to_owned()],
            }),
            preconditions: Some(ProfilePreconditions {
                projects: Some(ProfileProjectIds {
                    project_ids: vec!["TWO".to_owned(), "ONE".to_owned()],
                }),
            }),
        })
        .await
        .unwrap();
    let listed_profiles = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listed_profiles.profiles.len(), 1);
    assert_eq!(listed_profiles.profiles[0].profile_id, profile_id);
    let profile = profiles
        .get_profile(GetProfileRequest { profile_id })
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(
        profile
            .projects
            .iter()
            .map(|project| project.project_id.as_str())
            .collect::<Vec<_>>(),
        ["ONE", "TWO"]
    );
    let active_profile = profiles
        .get_active_profile(GetActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(active_profile.profile_id, profile_id);
    assert_eq!(active_profile.name, "work");

    let listed_projects = projects
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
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
        .unwrap();
    let appearance = projects
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner()
        .projects
        .into_iter()
        .find(|project| project.id == "ONE")
        .and_then(|project| project.appearance)
        .unwrap();
    assert_eq!(appearance.icon, "folder-heart");
    assert_eq!(appearance.color, "#123456");
    assert_eq!(appearance.color_override.as_deref(), Some("#123456"));
    projects
        .disable_project(DisableProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .unwrap();
    let already_disabled = projects
        .disable_project(DisableProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(already_disabled.code(), Code::FailedPrecondition);
    let enabled_profile_ids = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .unwrap()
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
        .unwrap();
    let reordered_profile_ids = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .unwrap()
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
        .unwrap()
        .into_inner()
        .actions
        .len();
    let action_id = command_palette
        .create_command_palette_action(CreateCommandPaletteActionRequest {
            configuration: Some(text_configuration(Some("Insert pwd"), "pwd", true)),
        })
        .await
        .unwrap()
        .into_inner()
        .command_palette_action_id;
    let actions = command_palette
        .list_command_palette_actions(ListCommandPaletteActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions;
    assert_eq!(actions.len(), initial_action_count + 1);
    let created_action = actions
        .iter()
        .find(|action| action.command_palette_action_id == action_id)
        .unwrap();
    assert!(
        created_action
            .configuration
            .as_ref()
            .unwrap()
            .definition
            .as_ref()
            .unwrap()
            .submit
    );
    command_palette
        .update_command_palette_action(UpdateCommandPaletteActionRequest {
            command_palette_action_id: action_id,
            configuration: Some(text_configuration(None, "ls", false)),
        })
        .await
        .unwrap();
    let updated_action = command_palette
        .list_command_palette_actions(ListCommandPaletteActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions
        .into_iter()
        .find(|action| action.command_palette_action_id == action_id)
        .unwrap();
    let updated_configuration = updated_action.configuration.unwrap();
    assert_eq!(updated_configuration.label, None);
    let updated_definition = updated_configuration.definition.unwrap();
    assert_eq!(
        updated_definition.value,
        Some(command_palette_action_definition::Value::Text(
            "ls".to_owned()
        ))
    );
    assert!(!updated_definition.submit);
    let profile_palette = command_palette
        .get_profile_command_palette(GetProfileCommandPaletteRequest { profile_id })
        .await
        .unwrap()
        .into_inner()
        .command_palette
        .unwrap();
    command_palette
        .replace_profile_command_palette(ReplaceProfileCommandPaletteRequest {
            profile_id,
            root_command_palette_menu_id: profile_palette.root_command_palette_menu_id,
            menus: profile_palette.menus,
        })
        .await
        .unwrap();
    let default_keybar = command_palette
        .get_profile_keybar(GetProfileKeybarRequest { profile_id })
        .await
        .unwrap()
        .into_inner()
        .keybar
        .unwrap();
    assert_eq!(default_keybar.actions.len(), 12);
    assert_eq!(
        default_keybar.actions[0].value,
        Some(terminal_action_target::Value::BuiltInAction(
            TerminalBuiltInAction::Escape.into()
        ))
    );
    command_palette
        .replace_profile_keybar(ReplaceProfileKeybarRequest {
            profile_id,
            actions: vec![
                TerminalActionTarget {
                    value: Some(terminal_action_target::Value::BuiltInAction(
                        TerminalBuiltInAction::PasteClipboard.into(),
                    )),
                },
                TerminalActionTarget {
                    value: Some(terminal_action_target::Value::CommandPaletteActionId(
                        action_id,
                    )),
                },
            ],
        })
        .await
        .unwrap();
    let placement_context = command_palette
        .get_command_palette_action_placements(GetCommandPaletteActionPlacementsRequest {
            command_palette_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .profiles;
    assert_eq!(placement_context.len(), 1);
    assert!(placement_context[0].placement.as_ref().unwrap().keybar);
    assert!(
        placement_context[0]
            .placement
            .as_ref()
            .unwrap()
            .command_palette_menu_ids
            .is_empty()
    );
    command_palette
        .replace_command_palette_action_placements(ReplaceCommandPaletteActionPlacementsRequest {
            command_palette_action_id: action_id,
            placements: vec![CommandPaletteActionPlacement {
                profile_id,
                command_palette_menu_ids: vec![profile_palette.root_command_palette_menu_id],
                keybar: true,
            }],
        })
        .await
        .unwrap();
    let placed = command_palette
        .get_command_palette_action_placements(GetCommandPaletteActionPlacementsRequest {
            command_palette_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .profiles
        .pop()
        .unwrap()
        .placement
        .unwrap();
    assert_eq!(
        placed.command_palette_menu_ids,
        [profile_palette.root_command_palette_menu_id]
    );
    assert!(placed.keybar);
    let in_use = command_palette
        .delete_command_palette_action(DeleteCommandPaletteActionRequest {
            command_palette_action_id: action_id,
        })
        .await
        .unwrap_err();
    assert_eq!(in_use.code(), Code::FailedPrecondition);
    assert_eq!(
        detail(&in_use).reason(),
        ErrorReason::CommandPaletteActionInUse
    );
    command_palette
        .replace_command_palette_action_placements(ReplaceCommandPaletteActionPlacementsRequest {
            command_palette_action_id: action_id,
            placements: vec![CommandPaletteActionPlacement {
                profile_id,
                command_palette_menu_ids: Vec::new(),
                keybar: false,
            }],
        })
        .await
        .unwrap();
    command_palette
        .delete_command_palette_action(DeleteCommandPaletteActionRequest {
            command_palette_action_id: action_id,
        })
        .await
        .unwrap();

    let mut terminal = TerminalSessionServiceClient::new(channel);
    let live_sessions = terminal
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert!(live_sessions.is_empty());
    let missing_project = projects
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "MISS".to_owned(),
            session_names: vec!["missing".to_owned()],
        })
        .await
        .unwrap_err();
    assert_eq!(missing_project.code(), Code::NotFound);
    assert_eq!(
        detail(&missing_project).reason(),
        ErrorReason::ProjectNotFound
    );
    let unavailable_project_mux = projects
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "ONE".to_owned(),
            session_names: vec!["one".to_owned()],
        })
        .await
        .unwrap_err();
    assert_eq!(unavailable_project_mux.code(), Code::Unavailable);
    assert_eq!(
        detail(&unavailable_project_mux).reason(),
        ErrorReason::TerminalUnavailable
    );
    let unavailable = terminal
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "work".to_owned(),
        })
        .await
        .unwrap_err();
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
        .unwrap();
    assert_eq!(rest.status(), reqwest::StatusCode::NOT_FOUND);

    let channel = connect(server.port()).await;
    let mut profiles = ProfileServiceClient::new(channel.clone());
    profiles
        .delete_profile_project(DeleteProfileProjectRequest {
            profile_id,
            project_id: "ONE".to_owned(),
        })
        .await
        .unwrap();
    profiles
        .delete_profile(DeleteProfileRequest { profile_id })
        .await
        .unwrap();
    let no_active_profile = profiles
        .get_active_profile(GetActiveProfileRequest {})
        .await
        .unwrap_err();
    assert_eq!(no_active_profile.code(), Code::NotFound);
    assert_eq!(detail(&no_active_profile).reason(), ErrorReason::NotFound);
    let mut projects = ProjectServiceClient::new(channel);
    for project_id in ["ONE", "TWO"] {
        projects
            .delete_project(DeleteProjectRequest {
                project_id: project_id.to_owned(),
            })
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn list_directory_hides_directories_with_only_git_ignored_descendants() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let self_ignored = project.path().join("self-ignored");
    let proxy_ignored_leaf = project.path().join("proxy-ignored").join("leaf");
    let source = project.path().join("source");
    std::fs::create_dir(project.path().join(".git")).unwrap();
    std::fs::create_dir(&self_ignored).unwrap();
    std::fs::create_dir_all(&proxy_ignored_leaf).unwrap();
    std::fs::create_dir(&source).unwrap();
    std::fs::write(self_ignored.join(".gitignore"), "*\n").unwrap();
    std::fs::write(self_ignored.join("entry.bin"), "ignored\n").unwrap();
    std::fs::write(proxy_ignored_leaf.join(".gitignore"), "*\n").unwrap();
    std::fs::write(proxy_ignored_leaf.join("entry.bin"), "ignored\n").unwrap();
    std::fs::write(source.join("main.rs"), "visible\n").unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    ProjectServiceClient::new(channel.clone())
        .create_project(CreateProjectRequest {
            project_id: "IGN".to_owned(),
            display_name: "ignore fixture".to_owned(),
            directory: project.path().to_string_lossy().into_owned(),
            mux_session_name: "ignore_fixture".to_owned(),
            color: None,
            viewable_extensions: Vec::new(),
            file_ignore_mode: mimux_wire::v1::ProjectFileIgnoreMode::GitIgnore.into(),
        })
        .await
        .unwrap();

    let listing = FileServiceClient::new(channel)
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::Project(ProjectDirectory {
                project_id: "IGN".to_owned(),
                path: project.path().to_string_lossy().into_owned(),
            })),
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();

    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["source"]
    );
}

async fn create_persisted_projects(home: &Path, workspace: &Path) {
    let server = support::spawn_on_free_port(|port| spawn_hermetic_server(port, home, workspace));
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
                viewable_extensions: vec!["md".to_owned()],
                file_ignore_mode: mimux_wire::v1::ProjectFileIgnoreMode::GitIgnore.into(),
            })
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn project_catalog_persists_across_server_restarts() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    create_persisted_projects(home.path(), workspace.path()).await;

    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let response = ProjectServiceClient::new(connect(server.port()).await)
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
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
