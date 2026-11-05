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

mod support;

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

#[tokio::test]
async fn profile_project_addition_rpcs_report_the_profile_capacity() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    let project_ids = (0..31).map(numbered_project_id).collect::<Vec<_>>();
    for (index, project_id) in project_ids.iter().enumerate() {
        projects
            .create_project(support::create_project_request(&support::new_project(
                project_id,
                &format!("project {index}"),
                home.path().join(format!("project-{index}")),
                &format!("project-{index}"),
            )))
            .await
            .unwrap();
    }
    let mut profiles = ProfileServiceClient::new(channel);
    let profile_id = profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: project_ids[..30].to_vec(),
        })
        .await
        .unwrap();

    let append_error = profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec![project_ids[30].clone()],
        })
        .await
        .unwrap_err();
    assert_eq!(append_error.code(), Code::ResourceExhausted);
    assert_eq!(
        detail(&append_error).reason(),
        ErrorReason::ProfileProjectLimitReached
    );

    let update_error = profiles
        .update_profile(UpdateProfileRequest {
            profile_id,
            changes: Some(ProfileChanges {
                projects: Some(ProfileProjectIds {
                    project_ids: project_ids.clone(),
                }),
            }),
            update_mask: Some(FieldMask {
                paths: vec!["projects".to_owned()],
            }),
            preconditions: Some(ProfilePreconditions {
                projects: Some(ProfileProjectIds {
                    project_ids: project_ids[..30].to_vec(),
                }),
            }),
        })
        .await
        .unwrap_err();
    assert_eq!(update_error.code(), Code::ResourceExhausted);
    assert_eq!(
        detail(&update_error).reason(),
        ErrorReason::ProfileProjectLimitReached
    );

    let stored = profiles
        .get_profile(GetProfileRequest { profile_id })
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(stored.projects.len(), 30);
}

#[tokio::test]
async fn profile_appearance_rpc_validates_choices_and_reports_pair_and_edit_conflicts() {
    use mimux_wire::pb::{ProfileAppearance, UpdateProfileAppearanceRequest};
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = ProfileServiceClient::new(connect(server.port()).await);
    for name in ["work", "personal"] {
        client
            .create_profile(CreateProfileRequest {
                profile_name: name.to_owned(),
            })
            .await
            .unwrap();
    }
    let initial = client
        .list_profiles(ListProfilesRequest {})
        .await
        .unwrap()
        .into_inner()
        .profiles;
    let work_id = initial[0].profile_id;
    let personal_id = initial[1].profile_id;
    assert_ne!(initial[0].appearance, initial[1].appearance);
    let desired = ProfileAppearance {
        icon: "gamepad-2".to_owned(),
        color: "#628ee8".to_owned(),
    };
    let update = UpdateProfileAppearanceRequest {
        profile_id: work_id,
        appearance: Some(desired.clone()),
        appearance_observed: initial[0].appearance.clone(),
    };
    for _ in 0..2 {
        client
            .update_profile_appearance(update.clone())
            .await
            .unwrap();
    }
    let duplicate = client
        .update_profile_appearance(UpdateProfileAppearanceRequest {
            profile_id: personal_id,
            appearance: Some(desired.clone()),
            appearance_observed: initial[1].appearance.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(duplicate.code(), Code::AlreadyExists);
    assert_eq!(
        detail(&duplicate).reason(),
        ErrorReason::ProfileAppearanceInUse
    );
    assert_eq!(detail(&duplicate).profile_name.as_deref(), Some("work"));
    let personal = ProfileAppearance {
        icon: "gamepad-2".to_owned(),
        color: "#ef72a8".to_owned(),
    };
    client
        .update_profile_appearance(UpdateProfileAppearanceRequest {
            profile_id: personal_id,
            appearance: Some(personal.clone()),
            appearance_observed: initial[1].appearance.clone(),
        })
        .await
        .unwrap();
    client
        .update_profile_appearance(UpdateProfileAppearanceRequest {
            profile_id: personal_id,
            appearance: Some(ProfileAppearance {
                icon: "pizza".to_owned(),
                color: desired.color.clone(),
            }),
            appearance_observed: Some(personal),
        })
        .await
        .unwrap();
    assert_profile_appearance_rejections(&mut client, update, initial[1].appearance.clone()).await;
    client
        .set_active_profile(SetActiveProfileRequest {
            profile_id: work_id,
        })
        .await
        .unwrap();
    let active = client
        .get_active_profile(GetActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(active.appearance, Some(desired));
}

async fn assert_profile_appearance_rejections(
    client: &mut ProfileServiceClient<Channel>,
    update: mimux_wire::pb::UpdateProfileAppearanceRequest,
    stale_appearance: Option<mimux_wire::pb::ProfileAppearance>,
) {
    use mimux_wire::pb::{ProfileAppearance, UpdateProfileAppearanceRequest};
    for appearance in [
        None,
        Some(ProfileAppearance {
            icon: "gamepad-2".to_owned(),
            color: "#123456".to_owned(),
        }),
        Some(ProfileAppearance {
            icon: "not-a-lucide-icon".to_owned(),
            color: "#628ee8".to_owned(),
        }),
    ] {
        let invalid = client
            .update_profile_appearance(UpdateProfileAppearanceRequest {
                appearance,
                ..update.clone()
            })
            .await
            .unwrap_err();
        assert_eq!(invalid.code(), Code::InvalidArgument);
    }
    let stale = client
        .update_profile_appearance(UpdateProfileAppearanceRequest {
            appearance: stale_appearance,
            ..update
        })
        .await
        .unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    assert_eq!(
        detail(&stale).reason(),
        ErrorReason::ProfileAppearanceConflict
    );
}

async fn verify_hidden_directory_pages(
    client: &mut FileServiceClient<Channel>,
    show_hidden_files: bool,
) {
    let request = ListDirectoryRequest {
        target: Some(list_directory_request::Target::Home(
            mimux_wire::pb::HomeDirectory {},
        )),
        page_size: 1,
        show_hidden_files,
        ..Default::default()
    };
    let first = client
        .list_directory(request.clone())
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(
        first.entries[0].name,
        if show_hidden_files {
            ".cache"
        } else {
            "needle.txt"
        }
    );
    let token = first.next_page_token.unwrap();
    let mismatch = client
        .list_directory(ListDirectoryRequest {
            page_token: Some(token.clone()),
            show_hidden_files: !show_hidden_files,
            ..request.clone()
        })
        .await
        .unwrap_err();
    assert_eq!(mismatch.code(), Code::InvalidArgument);
    let second = client
        .list_directory(ListDirectoryRequest {
            page_token: Some(token),
            ..request
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(
        second.entries[0].name,
        if show_hidden_files {
            ".needle.txt"
        } else {
            "second.txt"
        }
    );
}

async fn verify_hidden_search(client: &mut FileServiceClient<Channel>, show_hidden_files: bool) {
    for folder_only in [true, false] {
        let result = client
            .search_files(SearchFilesRequest {
                query: "needle".into(),
                target: Some(search_files_request::Target::Home(
                    mimux_wire::pb::HomeDirectory {},
                )),
                folder_only,
                show_hidden_files,
            })
            .await
            .unwrap()
            .into_inner();
        let mut paths = result
            .entries
            .iter()
            .map(|entry| entry.relative_path.as_str())
            .collect::<Vec<_>>();
        paths.sort_unstable();
        let expected = match (show_hidden_files, folder_only) {
            (false, _) => vec!["needle.txt"],
            (true, true) => vec![".needle.txt", "needle.txt"],
            (true, false) => vec![".cache/needle.txt", ".needle.txt", "needle.txt"],
        };
        assert_eq!(paths, expected);
    }
}

#[tokio::test]
async fn hidden_file_visibility_binds_directory_pages_and_search_traversal() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".cache")).unwrap();
    for name in [
        "needle.txt",
        "second.txt",
        ".needle.txt",
        ".cache/needle.txt",
        ".cache/.private.txt",
    ] {
        std::fs::write(home.path().join(name), "hidden fixture").unwrap();
    }
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = FileServiceClient::new(connect(server.port()).await);
    for show_hidden_files in [false, true] {
        verify_hidden_directory_pages(&mut client, show_hidden_files).await;
        verify_hidden_search(&mut client, show_hidden_files).await;
    }
    let directory = home.path().join(".cache").to_string_lossy().into_owned();
    let listing = client
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(
                directory.clone(),
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].name, "needle.txt");
    let search = client
        .search_files(SearchFilesRequest {
            query: "needle".into(),
            target: Some(search_files_request::Target::AbsolutePath(directory)),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(search.entries.len(), 1);
    assert_eq!(search.entries[0].relative_path, "needle.txt");
    let read = client
        .read_file(ReadFileRequest {
            path: home
                .path()
                .join(".needle.txt")
                .to_string_lossy()
                .into_owned(),
            host: None,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(read.data, b"hidden fixture");
}

#[tokio::test]
async fn read_file_highlights_only_supported_source() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let source = home.path().join("main.rs");
    let plain = home.path().join("notes.txt");
    for path in [&source, &plain] {
        std::fs::write(path, "fn main() {}\n").unwrap();
    }
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = FileServiceClient::new(connect(server.port()).await);

    let highlighted = client
        .read_file(ReadFileRequest {
            path: source.to_string_lossy().into_owned(),
            host: None,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .syntax_highlight
        .unwrap();
    let plain = client
        .read_file(ReadFileRequest {
            path: plain.to_string_lossy().into_owned(),
            host: None,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();

    assert_eq!(highlighted.token_byte_gaps[0], 0);
    assert_eq!(highlighted.token_byte_lengths[0], 2);
    assert_eq!(
        highlighted.token_classes[0],
        i32::from(SyntaxTokenClass::Keyword)
    );
    assert_eq!(plain.syntax_highlight, None);
}

#[tokio::test]
async fn directory_pages_and_folder_search_cover_entries_beyond_the_first_page() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join(".entry-secret.txt"), "").unwrap();
    std::fs::create_dir(home.path().join(".entry-cache")).unwrap();
    std::fs::write(home.path().join(".entry-cache/entry-404.txt"), "").unwrap();
    for index in 0..405 {
        std::fs::write(home.path().join(format!("entry-{index:03}.txt")), "").unwrap();
    }
    std::fs::create_dir(home.path().join("child")).unwrap();
    std::fs::write(home.path().join("child/entry-404.txt"), "").unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = FileServiceClient::new(connect(server.port()).await);
    let target = Some(list_directory_request::Target::Home(
        mimux_wire::pb::HomeDirectory {},
    ));
    let mut page_token = None;
    let mut names = Vec::new();
    for expected_size in [200, 200, 6] {
        let page = client
            .list_directory(ListDirectoryRequest {
                show_hidden_files: false,
                target: target.clone(),
                page_token,
                page_size: 0,
            })
            .await
            .unwrap()
            .into_inner()
            .directory
            .unwrap();
        assert_eq!(page.entries.len(), expected_size);
        names.extend(page.entries.into_iter().map(|entry| entry.name));
        page_token = page.next_page_token;
    }
    assert!(page_token.is_none());
    assert_eq!(names.len(), 406);
    assert_eq!(names[0], "child");
    assert_eq!(names[405], "entry-404.txt");
    assert_eq!(
        names
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        406
    );
    for (page_size, page_token) in [(501, None), (200, Some("broken".into()))] {
        let error = client
            .list_directory(ListDirectoryRequest {
                show_hidden_files: false,
                target: target.clone(),
                page_size,
                page_token,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
    }
    let search = client
        .search_files(SearchFilesRequest {
            show_hidden_files: false,
            query: "entry-404.txt".into(),
            folder_only: true,
            target: Some(search_files_request::Target::Home(
                mimux_wire::pb::HomeDirectory {},
            )),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(search.entries.len(), 1);
    assert_eq!(search.entries[0].relative_path, "entry-404.txt");
    assert_eq!(search.incomplete_reasons, Vec::<i32>::new());
    let partial = client
        .search_files(SearchFilesRequest {
            show_hidden_files: false,
            query: "entry".into(),
            folder_only: true,
            target: Some(search_files_request::Target::Home(
                mimux_wire::pb::HomeDirectory {},
            )),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(partial.entries.len(), 200);
    assert_eq!(
        partial.incomplete_reasons,
        [i32::from(
            mimux_wire::pb::SearchFilesIncompleteReason::ResultLimit
        )]
    );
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

#[tokio::test(flavor = "multi_thread")]
async fn action_colors_persist_across_restart_and_can_be_changed_or_cleared() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let mut configuration = text_configuration(Some("Colored action"), "pwd", false);
    configuration.appearance.as_mut().unwrap().color = Some(" #A0DD72 ".to_owned());
    let action_id = client
        .create_terminal_action(CreateTerminalActionRequest {
            configuration: Some(configuration.clone()),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    drop(client);
    drop(server);

    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    for expected in [Some("#a0dd72"), Some("#39a89f"), None] {
        if expected != Some("#a0dd72") {
            configuration.appearance.as_mut().unwrap().color = expected.map(str::to_owned);
            client
                .update_terminal_action(UpdateTerminalActionRequest {
                    configuration_observed: None,
                    terminal_action_id: action_id,
                    configuration: Some(configuration.clone()),
                })
                .await
                .unwrap();
        }
        let actions = client
            .list_terminal_actions(ListTerminalActionsRequest {})
            .await
            .unwrap()
            .into_inner()
            .actions;
        let saved = actions
            .into_iter()
            .find(|action| action.terminal_action_id == action_id)
            .unwrap()
            .configuration
            .unwrap();
        assert_eq!(
            saved.appearance.as_ref().unwrap().color.as_deref(),
            expected
        );
        assert_eq!(
            saved.appearance.as_ref().unwrap().icon,
            configuration.appearance.as_ref().unwrap().icon
        );
        assert_eq!(saved.definition, configuration.definition);
    }

    for color in ["orange", "#abcd", "#gg0000", ""] {
        configuration.appearance.as_mut().unwrap().color = Some(color.to_owned());
        let status = client
            .update_terminal_action(UpdateTerminalActionRequest {
                configuration_observed: None,
                terminal_action_id: action_id,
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
    std::fs::write(
        project_one_directory.join(".gitignore"),
        "target/\n*.log\n.ignored.env\n",
    )
    .unwrap();
    std::fs::write(project_one_directory.join("source/.gitignore"), "*.tmp\n").unwrap();
    std::fs::write(project_one_directory.join("source/hidden.tmp"), "ignored\n").unwrap();
    std::fs::write(project_one_directory.join("debug.log"), "ignored\n").unwrap();
    std::fs::write(project_one_directory.join(".ignored.env"), "ignored\n").unwrap();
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
    assert!(constraints.size_bytes_max > 0);
    let uploaded = files
        .upload_file(UploadFileRequest {
            directory_path: upload_directory.to_string_lossy().into_owned(),
            file_name: "video.MOV".to_owned(),
            data: b"gRPC file body".to_vec(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(uploaded.size_bytes, 14);
    let read = files
        .read_file(ReadFileRequest {
            path: uploaded.path,
            host: None,
            ..Default::default()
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
            ..Default::default()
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
            host: None,
            ..Default::default()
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
            vec!["md"],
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
        let project = mimux_models::NewProject {
            color: color.map(|color| mimux_models::ProjectColor::try_new(color).unwrap()),
            viewable_extensions: mimux_models::ViewableFileExtensions::try_new(
                viewable_extensions.into_iter().map(str::to_owned).collect(),
            )
            .unwrap(),
            ..support::new_project(project_id, display_name, directory, mux_session_name)
        };
        projects
            .create_project(support::create_project_request(&project))
            .await
            .unwrap();
    }
    let project_with_no_selected_extensions = projects
        .get_project(GetProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .project
        .unwrap();
    assert_eq!(
        project_with_no_selected_extensions.viewable_extensions,
        Vec::<String>::new()
    );
    let filtered_listing = files
        .list_directory(ListDirectoryRequest {
            show_hidden_files: true,
            target: Some(list_directory_request::Target::Project(
                mimux_wire::pb::ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                },
            )),
            ..Default::default()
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
    assert!(filtered_names.contains(&".gitignore"));
    assert!(!filtered_names.contains(&".git"));
    assert!(!filtered_names.contains(&"target"));
    assert!(!filtered_names.contains(&"debug.log"));
    assert!(filtered_names.contains(&"visible.rs"));
    let recursive = files
        .search_files(SearchFilesRequest {
            show_hidden_files: false,
            query: "VIS RS".to_owned(),
            target: Some(search_files_request::Target::Project(ProjectDirectory {
                project_id: "ONE".to_owned(),
                path: project_one_directory.to_string_lossy().into_owned(),
            })),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(recursive.entries.len(), 1);
    assert!(recursive.entries[0].relative_path.ends_with("visible.rs"));
    let root = &recursive.roots[recursive.entries[0].root_index as usize];
    assert_eq!(root.project_id.as_deref(), Some("ONE"));
    assert_eq!(recursive.incomplete_reasons, Vec::<i32>::new());
    for ignored_query in ["target", "hidden", "ignored.env"] {
        let ignored = files
            .search_files(SearchFilesRequest {
                query: ignored_query.to_owned(),
                show_hidden_files: true,
                target: Some(search_files_request::Target::Project(ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                })),
                ..Default::default()
            })
            .await
            .unwrap()
            .into_inner();
        assert_eq!(
            ignored.entries,
            Vec::<mimux_wire::pb::SearchFileEntry>::new()
        );
        assert_eq!(ignored.incomplete_reasons, Vec::<i32>::new());
    }
    let blank_search = files
        .search_files(SearchFilesRequest {
            query: "   ".to_owned(),
            target: Some(search_files_request::Target::Home(
                mimux_wire::pb::HomeDirectory {},
            )),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(blank_search.code(), Code::InvalidArgument);
    let absolute_listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(
                project_one_directory.to_string_lossy().into_owned(),
            )),
            ..Default::default()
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
        .create_project(support::create_project_request(&support::new_project(
            "ONE",
            "duplicate",
            "/projects/duplicate",
            "duplicate",
        )))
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
                display_name: Some("one project".to_owned()),
                color: Some(StringPatchField {
                    operation: Some(string_patch_field::Operation::Set("#abcdef".to_owned())),
                }),
                viewable_extensions: Some(ProjectViewableExtensions {
                    extensions: vec!["md".to_owned(), "rs".to_owned()],
                }),
                file_ignore_mode: Some(mimux_wire::pb::ProjectFileIgnoreMode::ShowAll.into()),
                ..ProjectChanges::default()
            }),
            acknowledged_warnings: Vec::new(),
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
        mimux_wire::pb::ProjectFileIgnoreMode::ShowAll as i32
    );
    let unfiltered_project_listing = files
        .list_directory(ListDirectoryRequest {
            show_hidden_files: true,
            target: Some(list_directory_request::Target::Project(
                mimux_wire::pb::ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                },
            )),
            ..Default::default()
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
    let no_changes = projects
        .update_project(UpdateProjectRequest {
            project_id: "ONE".to_owned(),
            changes: Some(ProjectChanges::default()),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(no_changes.code(), Code::InvalidArgument);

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
            terminal_tab_title: mimux_wire::pb::ProjectTerminalTabTitle::IconProjectName as i32,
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
    assert_eq!(
        appearance.terminal_tab_title,
        mimux_wire::pb::ProjectTerminalTabTitle::IconProjectName as i32
    );
    assert_eq!(appearance.icon, "folder-heart");
    assert_eq!(appearance.color, "#123456");
    assert_eq!(appearance.color_override.as_deref(), Some("#123456"));
    for terminal_tab_title in [0, 99] {
        let invalid = projects
            .set_project_appearance(SetProjectAppearanceRequest {
                project_id: "ONE".to_owned(),
                icon: "folder-heart".to_owned(),
                color_override: None,
                terminal_tab_title,
            })
            .await
            .unwrap_err();
        assert_eq!(invalid.code(), Code::InvalidArgument);
    }

    projects
        .pause_project(PauseProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .unwrap();
    let already_paused = projects
        .pause_project(PauseProjectRequest {
            project_id: "TWO".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(already_paused.code(), Code::FailedPrecondition);
    let active_profile_project_ids = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .unwrap()
        .into_inner()
        .profiles[0]
        .projects
        .iter()
        .map(|project| project.project_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(active_profile_project_ids, ["ONE"]);
    projects
        .resume_project(ResumeProjectRequest {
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

    let mut command_palette = TerminalActionServiceClient::new(channel.clone());
    let initial_action_count = command_palette
        .list_terminal_actions(ListTerminalActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions
        .len();
    let action_id = command_palette
        .create_terminal_action(CreateTerminalActionRequest {
            configuration: Some(text_configuration(Some("Insert pwd"), "pwd", true)),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    let actions = command_palette
        .list_terminal_actions(ListTerminalActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions;
    assert_eq!(actions.len(), initial_action_count + 1);
    let created_action = actions
        .iter()
        .find(|action| action.terminal_action_id == action_id)
        .unwrap();
    assert!(matches!(
        created_action
            .configuration
            .as_ref()
            .unwrap()
            .definition
            .as_ref()
            .unwrap()
            .value
            .as_ref(),
        Some(terminal_action_definition::Value::Text(
            TerminalTextAction { submit: true, .. }
        ))
    ));
    command_palette
        .update_terminal_action(UpdateTerminalActionRequest {
            configuration_observed: None,
            terminal_action_id: action_id,
            configuration: Some(text_configuration(None, "ls", false)),
        })
        .await
        .unwrap();
    let updated_action = command_palette
        .list_terminal_actions(ListTerminalActionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .actions
        .into_iter()
        .find(|action| action.terminal_action_id == action_id)
        .unwrap();
    let updated_configuration = updated_action.configuration.unwrap();
    assert_eq!(
        updated_configuration.appearance.as_ref().unwrap().label,
        None
    );
    let updated_definition = updated_configuration.definition.unwrap();
    assert_eq!(
        updated_definition.value,
        Some(terminal_action_definition::Value::Text(
            TerminalTextAction {
                text: "ls".to_owned(),
                submit: false
            }
        ))
    );
    let layout = command_palette
        .get_terminal_layouts(mimux_wire::pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner()
        .layouts
        .remove(0)
        .configuration
        .unwrap();
    let menu_id = layout.cmd_palette_menu_id;
    let keybar_id = layout.terminal_keybar_id;
    let profile_palette = command_palette
        .get_command_palette_menu_graph(GetCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: menu_id,
        })
        .await
        .unwrap()
        .into_inner()
        .command_palette
        .unwrap();
    command_palette
        .replace_command_palette_menu_graph(ReplaceCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: menu_id,
            root_command_palette_menu_id: profile_palette.root_command_palette_menu_id,
            menus: profile_palette.menus,
        })
        .await
        .unwrap();
    let default_keybar = command_palette
        .get_terminal_keybar(GetTerminalKeybarRequest {
            terminal_keybar_id: keybar_id,
        })
        .await
        .unwrap()
        .into_inner()
        .keybar
        .unwrap();
    assert_eq!(default_keybar.actions.len(), 12);
    let escape = built_in_action(&mut command_palette, TerminalBuiltInAction::Escape).await;
    let paste = built_in_action(&mut command_palette, TerminalBuiltInAction::PasteClipboard).await;
    assert_eq!(default_keybar.actions[0], escape.terminal_action_id);
    command_palette
        .replace_terminal_keybar(ReplaceTerminalKeybarRequest {
            terminal_keybar_id: keybar_id,
            title: None,
            actions: vec![paste.terminal_action_id, action_id],
        })
        .await
        .unwrap();
    let placement_context = command_palette
        .get_terminal_action_placements(GetTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .placements
        .unwrap();
    assert_eq!(placement_context.keybars.len(), 1);
    assert_eq!(
        placement_context
            .placement
            .as_ref()
            .unwrap()
            .terminal_keybar_ids,
        [keybar_id]
    );
    assert_eq!(
        placement_context
            .placement
            .as_ref()
            .unwrap()
            .command_palette_menu_ids,
        Vec::<i64>::new()
    );
    command_palette
        .replace_terminal_action_placements(ReplaceTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
            placement: Some(TerminalActionPlacement {
                command_palette_menu_ids: vec![profile_palette.root_command_palette_menu_id],
                terminal_keybar_ids: vec![keybar_id],
            }),
        })
        .await
        .unwrap();
    let placed = command_palette
        .get_terminal_action_placements(GetTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .placements
        .unwrap()
        .placement
        .unwrap();
    assert_eq!(
        placed.command_palette_menu_ids,
        [profile_palette.root_command_palette_menu_id]
    );
    assert_eq!(placed.terminal_keybar_ids, [keybar_id]);
    let in_use = command_palette
        .delete_terminal_action(DeleteTerminalActionRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap_err();
    assert_eq!(in_use.code(), Code::FailedPrecondition);
    assert_eq!(detail(&in_use).reason(), ErrorReason::TerminalActionInUse);
    command_palette
        .replace_terminal_action_placements(ReplaceTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
            placement: Some(TerminalActionPlacement {
                command_palette_menu_ids: Vec::new(),
                terminal_keybar_ids: Vec::new(),
            }),
        })
        .await
        .unwrap();
    command_palette
        .delete_terminal_action(DeleteTerminalActionRequest {
            terminal_action_id: action_id,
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
    assert_eq!(live_sessions, Vec::<String>::new());
    let missing_project = projects
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            host: None,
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
            host: None,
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
            host: None,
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
        .create_project(support::create_project_request(&support::new_project(
            "IGN",
            "ignore fixture",
            project.path(),
            "ignore_fixture",
        )))
        .await
        .unwrap();

    let listing = FileServiceClient::new(channel)
        .list_directory(ListDirectoryRequest {
            show_hidden_files: false,
            target: Some(list_directory_request::Target::Project(ProjectDirectory {
                project_id: "IGN".to_owned(),
                path: project.path().to_string_lossy().into_owned(),
            })),
            ..Default::default()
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
        let project = mimux_models::NewProject {
            color: color.map(|color| mimux_models::ProjectColor::try_new(color).unwrap()),
            ..support::new_project(project_id, display_name, directory, mux_session_name)
        };
        projects
            .create_project(support::create_project_request(&project))
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn session_and_directory_changes_require_acknowledged_warnings() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    create_persisted_projects(home.path(), workspace.path()).await;
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut projects = ProjectServiceClient::new(connect(server.port()).await);
    let rename = |acknowledged_warnings: Vec<i32>| UpdateProjectRequest {
        project_id: "LOM".to_owned(),
        changes: Some(ProjectChanges {
            directory: Some("/h/projects/loom-next".to_owned()),
            mux_session_name: Some("loom_next".to_owned()),
            ..ProjectChanges::default()
        }),
        acknowledged_warnings,
    };

    let unacknowledged = projects
        .update_project(rename(Vec::new()))
        .await
        .unwrap_err();
    assert_eq!(unacknowledged.code(), Code::FailedPrecondition);
    let unacknowledged = detail(&unacknowledged);
    assert_eq!(
        unacknowledged.reason(),
        ErrorReason::ProjectUpdateWarningsUnacknowledged
    );
    assert_eq!(
        unacknowledged.project_update_warnings,
        [
            i32::from(ProjectUpdateWarning::MuxSessionRenamed),
            i32::from(ProjectUpdateWarning::DirectoryRenamed)
        ]
    );
    assert_eq!(catalog(&mut projects).await[0].directory, "/h/projects/loom");

    let partially_acknowledged = projects
        .update_project(rename(vec![i32::from(
            ProjectUpdateWarning::MuxSessionRenamed,
        )]))
        .await
        .unwrap_err();
    assert_eq!(partially_acknowledged.code(), Code::FailedPrecondition);
    assert_eq!(
        detail(&partially_acknowledged).project_update_warnings,
        [i32::from(ProjectUpdateWarning::DirectoryRenamed)]
    );

    let unknown_acknowledgement = projects.update_project(rename(vec![99])).await.unwrap_err();
    assert_eq!(unknown_acknowledgement.code(), Code::InvalidArgument);

    projects
        .update_project(rename(vec![
            i32::from(ProjectUpdateWarning::MuxSessionRenamed),
            i32::from(ProjectUpdateWarning::DirectoryRenamed),
        ]))
        .await
        .unwrap();
    let updated = &catalog(&mut projects).await[0];
    assert_eq!(updated.directory, "/h/projects/loom-next");
    assert_eq!(updated.mux_session_name, "loom_next");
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
            .all(|project| project.status == i32::from(ProjectStatus::Active))
    );
}

async fn catalog(projects: &mut ProjectServiceClient<Channel>) -> Vec<mimux_wire::pb::Project> {
    let first = projects
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner()
        .projects;
    let repeated = projects
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner()
        .projects;
    assert_eq!(repeated, first);
    first
}

#[tokio::test]
async fn project_catalog_stays_fresh_after_each_mutation() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut projects = ProjectServiceClient::new(connect(server.port()).await);
    assert_eq!(
        catalog(&mut projects).await,
        Vec::<mimux_wire::pb::Project>::new()
    );
    for id in ["ZED", "LOM"] {
        projects
            .create_project(support::create_project_request(&support::new_project(
                id,
                id,
                format!("/projects/{id}"),
                &id.to_ascii_lowercase(),
            )))
            .await
            .unwrap();
        assert!(
            catalog(&mut projects)
                .await
                .iter()
                .any(|project| project.id == id)
        );
    }
    let listed = catalog(&mut projects).await;
    assert_eq!(
        listed
            .iter()
            .map(|project| project.id.as_str())
            .collect::<Vec<_>>(),
        ["LOM", "ZED"]
    );
    projects
        .update_project(UpdateProjectRequest {
            project_id: "LOM".to_owned(),
            changes: Some(ProjectChanges {
                display_name: Some("Updated catalog".to_owned()),
                ..ProjectChanges::default()
            }),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(
        catalog(&mut projects).await[0].display_name,
        "Updated catalog"
    );
    projects
        .set_project_appearance(SetProjectAppearanceRequest {
            terminal_tab_title: mimux_wire::pb::ProjectTerminalTabTitle::IconProjectName as i32,
            project_id: "LOM".to_owned(),
            icon: "folder-heart".to_owned(),
            color_override: Some("#123456".to_owned()),
        })
        .await
        .unwrap();
    let appearance = catalog(&mut projects).await[0].appearance.clone().unwrap();
    assert_eq!(appearance.icon, "folder-heart");
    assert_eq!(appearance.color, "#123456");
    projects
        .pause_project(PauseProjectRequest {
            project_id: "LOM".to_owned(),
        })
        .await
        .unwrap();
    let listed = catalog(&mut projects).await;
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].status, i32::from(ProjectStatus::Paused));
    projects
        .resume_project(ResumeProjectRequest {
            project_id: "LOM".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(
        catalog(&mut projects).await[0].status,
        i32::from(ProjectStatus::Active)
    );
    projects
        .delete_project(DeleteProjectRequest {
            project_id: "LOM".to_owned(),
        })
        .await
        .unwrap();
    let listed = catalog(&mut projects).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, "ZED");
}

#[tokio::test]
async fn project_uploads_create_ignored_directories_and_number_collisions() {
    use mimux_wire::pb::UploadProjectFileRequest;

    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let root = home.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    projects
        .create_project(support::create_project_request(&support::new_project(
            "UP", "Uploads", &root, "uploads",
        )))
        .await
        .unwrap();
    let destination = root.join(".mimux/uploaded");
    let mut files = FileServiceClient::new(channel);
    let listing_request = ListDirectoryRequest {
        target: Some(list_directory_request::Target::ProjectUploads(
            ProjectDirectory {
                project_id: "UP".into(),
                path: destination.to_string_lossy().into_owned(),
            },
        )),
        ..Default::default()
    };
    let empty = files
        .list_directory(listing_request.clone())
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(empty.entries, Vec::<mimux_wire::pb::FileEntry>::new());
    assert!(!root.join(".mimux").exists());
    let upload = UploadProjectFileRequest {
        project_id: "UP".into(),
        directory_path: Some(destination.to_string_lossy().into_owned()),
        file_name: "note.md".into(),
        data: b"original".to_vec(),
        host: None,
    };
    let first = files
        .upload_project_file(upload.clone())
        .await
        .unwrap()
        .into_inner()
        .path;
    assert_eq!(Path::new(&first), destination.join("note.md"));
    assert_eq!(
        std::fs::read_to_string(root.join(".mimux/.gitignore")).unwrap(),
        "*\n"
    );
    let mut concurrent = files.clone();
    let (second, third) = tokio::join!(
        files.upload_project_file(upload.clone()),
        concurrent.upload_project_file(upload)
    );
    let mut names = [
        second.unwrap().into_inner().path,
        third.unwrap().into_inner().path,
    ];
    names.sort();
    assert_eq!(
        names,
        [
            mimux_models::host_path::to_text(&destination.join("note (1).md")),
            mimux_models::host_path::to_text(&destination.join("note (2).md"))
        ]
    );
    assert_eq!(std::fs::read(&first).unwrap(), b"original");
    let listing = files
        .list_directory(listing_request)
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries.len(), 3);
    let normal = files
        .list_directory(ListDirectoryRequest {
            show_hidden_files: false,
            target: Some(list_directory_request::Target::Project(ProjectDirectory {
                project_id: "UP".into(),
                path: root.to_string_lossy().into_owned(),
            })),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert!(!normal.entries.iter().any(|entry| entry.name == ".mimux"));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the journey verifies a destination change across settings and file operations"
)]
async fn project_upload_settings_round_trip_and_reject_an_outdated_confirmation() {
    use mimux_wire::pb::{
        ProjectUploadDirectory, UploadProjectFileRequest, project_upload_directory::Source,
    };

    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    projects
        .create_project(support::create_project_request(&support::new_project(
            "UP",
            "Uploads",
            home.path(),
            "uploads",
        )))
        .await
        .unwrap();
    let project = projects
        .get_project(GetProjectRequest {
            project_id: "UP".into(),
        })
        .await
        .unwrap()
        .into_inner()
        .project
        .unwrap();
    assert_eq!(
        project.upload_directory.unwrap().source,
        Some(Source::RelativePath(".mimux/uploaded".into()))
    );
    let destination = workspace.path().join("external/inbox");
    let configured = ProjectUploadDirectory {
        source: Some(Source::AbsolutePath(
            destination.to_string_lossy().into_owned(),
        )),
    };
    projects
        .update_project(UpdateProjectRequest {
            project_id: "UP".into(),
            changes: Some(ProjectChanges {
                upload_directory: Some(configured.clone()),
                ..Default::default()
            }),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap();
    let catalog = projects
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(catalog.projects[0].upload_directory, Some(configured));
    assert!(!destination.exists());
    let mut files = FileServiceClient::new(channel);
    let mut upload = UploadProjectFileRequest {
        project_id: "UP".into(),
        directory_path: Some(
            home.path()
                .join(".mimux/uploaded")
                .to_string_lossy()
                .into_owned(),
        ),
        file_name: "note.md".into(),
        data: b"outside".to_vec(),
        host: None,
    };
    let error = files.upload_project_file(upload.clone()).await.unwrap_err();
    assert_eq!(error.code(), Code::FailedPrecondition);
    assert_eq!(
        detail(&error).reason,
        ErrorReason::UploadDestinationChanged as i32
    );
    assert!(!destination.exists());
    upload.directory_path = Some(destination.to_string_lossy().into_owned());
    let uploaded = files
        .upload_project_file(upload.clone())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(Path::new(&uploaded.path), destination.join("note.md"));
    assert!(!destination.join(".gitignore").exists());
    // Omitting the confirmation accepts the current destination.
    upload.directory_path = None;
    upload.file_name = "sketch.md".into();
    let unconfirmed = files
        .upload_project_file(upload.clone())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(Path::new(&unconfirmed.path), destination.join("sketch.md"));
    upload.host = Some("notebook".into());
    let unknown_host = files.upload_project_file(upload).await.unwrap_err();
    assert_eq!(unknown_host.code(), Code::InvalidArgument);
    let listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::ProjectUploads(
                ProjectDirectory {
                    project_id: "UP".into(),
                    path: destination.to_string_lossy().into_owned(),
                },
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries[0].name, "note.md");
    #[cfg(unix)]
    {
        let alias = workspace.path().join("inbox-alias");
        std::os::unix::fs::symlink(&destination, &alias).unwrap();
        let alias = alias.to_string_lossy().into_owned();
        projects
            .update_project(UpdateProjectRequest {
                project_id: "UP".into(),
                changes: Some(ProjectChanges {
                    upload_directory: Some(ProjectUploadDirectory {
                        source: Some(Source::AbsolutePath(alias.clone())),
                    }),
                    ..Default::default()
                }),
                acknowledged_warnings: Vec::new(),
            })
            .await
            .unwrap();
        let listing = files
            .list_directory(ListDirectoryRequest {
                target: Some(list_directory_request::Target::ProjectUploads(
                    ProjectDirectory {
                        project_id: "UP".into(),
                        path: alias.clone(),
                    },
                )),
                ..Default::default()
            })
            .await
            .unwrap()
            .into_inner()
            .directory
            .unwrap();
        assert_eq!(listing.path, alias);
        assert_eq!(listing.entries[0].name, "note.md");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn push_subscriptions_register_against_a_stable_server_key_and_can_be_forgotten() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut push = PushNotificationServiceClient::new(connect(server.port()).await);

    let first_key = push
        .get_push_notification_server_key(GetPushNotificationServerKeyRequest {})
        .await
        .unwrap()
        .into_inner()
        .vapid_public_key;
    assert_eq!(first_key.len(), 65);
    assert_eq!(first_key[0], 4);
    let device_key = std::iter::once(4u8)
        .chain(std::iter::repeat_n(7u8, 64))
        .collect::<Vec<_>>();
    push.register_push_subscription(RegisterPushSubscriptionRequest {
        endpoint: "https://push.example/device-1".to_owned(),
        app_origin: "https://mimux.example".to_owned(),
        p256dh: device_key.clone(),
        auth: vec![1; 16],
    })
    .await
    .unwrap();
    let rejected = push
        .register_push_subscription(RegisterPushSubscriptionRequest {
            endpoint: "https://push.example/device-2".to_owned(),
            app_origin: "https://mimux.example/app".to_owned(),
            p256dh: device_key,
            auth: vec![1; 16],
        })
        .await
        .unwrap_err();
    assert_eq!(rejected.code(), Code::InvalidArgument);

    let server = server.restart(|port| spawn_hermetic_server(port, home.path(), workspace.path()));
    let mut push = PushNotificationServiceClient::new(connect(server.port()).await);
    let restarted_key = push
        .get_push_notification_server_key(GetPushNotificationServerKeyRequest {})
        .await
        .unwrap()
        .into_inner()
        .vapid_public_key;
    assert_eq!(restarted_key, first_key);
    push.unregister_push_subscription(UnregisterPushSubscriptionRequest {
        endpoint: "https://push.example/device-1".to_owned(),
    })
    .await
    .unwrap();
    push.unregister_push_subscription(UnregisterPushSubscriptionRequest {
        endpoint: "https://push.example/device-1".to_owned(),
    })
    .await
    .unwrap();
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

#[tokio::test(flavor = "multi_thread")]
async fn built_in_actions_share_the_catalog_placements_and_appearance_lifecycle() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    for action in [
        TerminalBuiltInAction::PreviousSession,
        TerminalBuiltInAction::NextSession,
    ] {
        let action = built_in_action(&mut client, action).await;
        assert!(action.configuration.unwrap().appearance.is_none());
    }
    let paste = built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard).await;
    let initial = paste.configuration.unwrap();
    assert!(initial.appearance.is_none());
    let desired = TerminalActionConfiguration {
        appearance: Some(TerminalActionAppearance {
            label: Some("Insert clipboard".into()),
            icon: "clipboard".into(),
            color: Some("#39a89f".into()),
        }),
        ..initial.clone()
    };
    let command = UpdateTerminalActionRequest {
        terminal_action_id: paste.terminal_action_id,
        configuration: Some(desired.clone()),
        configuration_observed: Some(initial.clone()),
    };
    for _ in 0..2 {
        client
            .update_terminal_action(command.clone())
            .await
            .unwrap();
    }
    assert_shared_built_in_placements(&mut client, paste.terminal_action_id).await;
    drop(client);
    drop(server);
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let saved = built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard).await;
    assert_eq!(saved.terminal_action_id, paste.terminal_action_id);
    assert_eq!(saved.configuration.as_ref(), Some(&desired));
    let stale = client
        .update_terminal_action(UpdateTerminalActionRequest {
            configuration: Some(initial.clone()),
            ..command.clone()
        })
        .await
        .unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    let mut icon_only = desired.clone();
    icon_only.appearance.as_mut().unwrap().label = None;
    client
        .update_terminal_action(UpdateTerminalActionRequest {
            configuration: Some(icon_only.clone()),
            configuration_observed: Some(desired),
            ..command.clone()
        })
        .await
        .unwrap();
    assert_eq!(
        built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard)
            .await
            .configuration,
        Some(icon_only.clone())
    );
    let reset = UpdateTerminalActionRequest {
        configuration: Some(initial.clone()),
        configuration_observed: Some(icon_only),
        ..command
    };
    for _ in 0..2 {
        client.update_terminal_action(reset.clone()).await.unwrap();
    }
    assert_eq!(
        built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard)
            .await
            .configuration,
        Some(initial)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_actions_protect_built_in_definitions_and_validate_appearances() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let paste = built_in_action(&mut client, TerminalBuiltInAction::PasteClipboard).await;
    let configuration = paste.configuration.unwrap();
    assert_eq!(
        client
            .create_terminal_action(CreateTerminalActionRequest {
                configuration: Some(configuration.clone())
            })
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        client
            .delete_terminal_action(DeleteTerminalActionRequest {
                terminal_action_id: paste.terminal_action_id
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    assert_eq!(
        client
            .update_terminal_action(UpdateTerminalActionRequest {
                terminal_action_id: paste.terminal_action_id,
                configuration: Some(text_configuration(Some("Changed"), "pwd", false)),
                configuration_observed: Some(configuration.clone())
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    for (label, icon, color) in [
        ("", "clipboard", "#39a89f"),
        ("Paste", "", "#39a89f"),
        ("Paste", "clipboard", "teal"),
    ] {
        let desired = TerminalActionConfiguration {
            appearance: Some(TerminalActionAppearance {
                label: Some(label.into()),
                icon: icon.into(),
                color: Some(color.into()),
            }),
            ..configuration.clone()
        };
        assert_eq!(
            client
                .update_terminal_action(UpdateTerminalActionRequest {
                    terminal_action_id: paste.terminal_action_id,
                    configuration: Some(desired),
                    configuration_observed: Some(configuration.clone())
                })
                .await
                .unwrap_err()
                .code(),
            Code::InvalidArgument
        );
    }
    let unknown = TerminalActionConfiguration {
        definition: Some(TerminalActionDefinition {
            value: Some(terminal_action_definition::Value::BuiltIn(999)),
        }),
        ..configuration
    };
    assert_eq!(
        client
            .create_terminal_action(CreateTerminalActionRequest {
                configuration: Some(unknown)
            })
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
}

async fn assert_shared_built_in_placements(
    client: &mut TerminalActionServiceClient<Channel>,
    action_id: i64,
) {
    let layout = client
        .get_terminal_layouts(mimux_wire::pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner()
        .layouts
        .remove(0)
        .configuration
        .unwrap();
    let graph = client
        .get_command_palette_menu_graph(GetCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: layout.cmd_palette_menu_id,
        })
        .await
        .unwrap()
        .into_inner()
        .command_palette
        .unwrap();
    let mut menu_ids = Vec::new();
    let mut keybar_ids = Vec::new();
    for name in ["work", "personal"] {
        let keybar_id = client
            .create_terminal_keybar(mimux_wire::pb::CreateTerminalKeybarRequest {
                title: name.into(),
                actions: vec![action_id],
            })
            .await
            .unwrap()
            .into_inner()
            .terminal_keybar_id;
        let mut graph = graph.clone();
        graph
            .menus
            .iter_mut()
            .find(|menu| menu.command_palette_menu_id == graph.root_command_palette_menu_id)
            .unwrap()
            .label = name.into();
        let menu_id = client
            .create_command_palette_menu_graph(
                mimux_wire::pb::CreateCommandPaletteMenuGraphRequest { graph: Some(graph) },
            )
            .await
            .unwrap()
            .into_inner()
            .cmd_palette_menu_id;
        keybar_ids.push(keybar_id);
        menu_ids.push(menu_id);
    }
    let placements = client
        .get_terminal_action_placements(GetTerminalActionPlacementsRequest {
            terminal_action_id: action_id,
        })
        .await
        .unwrap()
        .into_inner()
        .placements
        .unwrap()
        .placement
        .unwrap();
    assert!(
        menu_ids
            .iter()
            .all(|id| placements.command_palette_menu_ids.contains(id))
    );
    assert_eq!(placements.terminal_keybar_ids, keybar_ids);
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_action_kind_changes_replace_the_payload_without_changing_identity() {
    use mimux_wire::pb::{TerminalKeyCombination, TerminalKeyCombinationModifier};
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = TerminalActionServiceClient::new(connect(server.port()).await);
    let initial = text_configuration(Some("Switch kind"), "pwd", true);
    let id = client
        .create_terminal_action(CreateTerminalActionRequest {
            configuration: Some(initial.clone()),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_action_id;
    let keys = TerminalActionConfiguration {
        definition: Some(TerminalActionDefinition {
            value: Some(terminal_action_definition::Value::KeyCombination(
                TerminalKeyCombination {
                    key: "l".into(),
                    modifier: Some(TerminalKeyCombinationModifier::Control.into()),
                },
            )),
        }),
        ..initial.clone()
    };
    let mut observed = initial.clone();
    for configuration in [keys, initial] {
        client
            .update_terminal_action(UpdateTerminalActionRequest {
                terminal_action_id: id,
                configuration: Some(configuration.clone()),
                configuration_observed: Some(observed),
            })
            .await
            .unwrap();
        let saved = client
            .list_terminal_actions(ListTerminalActionsRequest {})
            .await
            .unwrap()
            .into_inner()
            .actions
            .into_iter()
            .find(|action| action.terminal_action_id == id)
            .unwrap();
        assert_eq!(saved.configuration.as_ref(), Some(&configuration));
        observed = configuration;
    }
    client
        .delete_terminal_action(DeleteTerminalActionRequest {
            terminal_action_id: id,
        })
        .await
        .unwrap();
}

#[path = "grpc_endpoints/catalog_changes.rs"]
mod catalog_changes;
#[path = "grpc_endpoints/profile_workspace.rs"]
mod profile_workspace;
#[path = "grpc_endpoints/terminal_controls.rs"]
mod terminal_controls;
#[path = "grpc_endpoints/terminal_layouts.rs"]
mod terminal_layouts;
