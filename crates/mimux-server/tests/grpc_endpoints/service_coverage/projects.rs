//! Covers the project service: creation, reads, updates, appearance, terminal session creation
//! without the project's checkout and without a multiplexer, and deletion.

use super::*;

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one server exercises every project RPC in dependency order"
)]
async fn project_service_rpcs_create_read_update_and_delete_projects() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel);
    create_projects_one_and_two(&mut projects, home.path()).await;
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
    let no_changes = projects
        .update_project(UpdateProjectRequest {
            project_id: "ONE".to_owned(),
            changes: Some(ProjectChanges::default()),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(no_changes.code(), Code::InvalidArgument);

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
    let missing_checkout = projects
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            host: None,
            project_id: "ONE".to_owned(),
            session_names: vec!["one".to_owned()],
        })
        .await
        .unwrap_err();
    assert_eq!(missing_checkout.code(), Code::FailedPrecondition);
    let missing_checkout = detail(&missing_checkout);
    assert_eq!(
        missing_checkout.reason(),
        ErrorReason::ProjectCheckoutMissing
    );
    assert_eq!(missing_checkout.project_id.as_deref(), Some("ONE"));
    assert_eq!(
        missing_checkout.path.as_deref(),
        home.path().join("one").to_str()
    );
    assert_eq!(missing_checkout.host.as_deref(), Some(support::HOST_NAME));

    std::fs::create_dir(home.path().join("one")).unwrap();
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

    for project_id in ["ONE", "TWO"] {
        projects
            .delete_project(DeleteProjectRequest {
                project_id: project_id.to_owned(),
            })
            .await
            .unwrap();
    }
}
