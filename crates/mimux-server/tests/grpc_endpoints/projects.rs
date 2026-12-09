//! Covers the project catalog: acknowledged warnings, persistence across restarts, and freshness
//! after mutations.

use super::*;

async fn create_persisted_projects(home: &Path, workspace: &Path) {
    let server = support::spawn_on_free_port(|port| spawn_hermetic_server(port, home, workspace));
    let mut projects = ProjectServiceClient::new(connect(server.port()).await);
    for (project_id, display_name, directory, mux_session_name, color) in [
        (
            "ZED",
            "zed-config",
            "/h/projects/zed-cfg",
            "zed_cfg",
            Some("#123456"),
        ),
        ("LOM", "loom", "/h/projects/loom", "loom_main", None),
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
    assert_eq!(
        catalog(&mut projects).await[0].directory,
        "/h/projects/loom"
    );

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
            selection: Some(mimux_wire::pb::pause_project_request::Selection::ProjectId(
                "LOM".to_owned(),
            )),
        })
        .await
        .unwrap();
    let listed = catalog(&mut projects).await;
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].status, i32::from(ProjectStatus::Paused));
    projects
        .resume_project(ResumeProjectRequest {
            selection: Some(
                mimux_wire::pb::resume_project_request::Selection::ProjectId("LOM".to_owned()),
            ),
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
