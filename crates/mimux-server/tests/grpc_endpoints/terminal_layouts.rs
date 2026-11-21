use mimux_wire::pb;

use super::*;

async fn create_layout(
    client: &mut TerminalActionServiceClient<Channel>,
    title: &str,
    keybar: i64,
) -> i64 {
    client
        .create_terminal_layout(pb::CreateTerminalLayoutRequest {
            configuration: Some(pb::TerminalLayoutConfiguration {
                title: title.into(),
                icon: "terminal".into(),
                color: "#f47700".into(),
                cmd_palette_menu_id: 1,
                terminal_keybar_id: keybar,
                terminal_controls_id: 1,
            }),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_layout_id
}

async fn create_project_with_layout(
    client: &mut ProjectServiceClient<Channel>,
    home: &Path,
    id: &str,
    selected: Option<i64>,
) {
    let directory = home.join(id);
    std::fs::create_dir(&directory).unwrap();
    let project = support::new_project(id, id, &directory, &id.to_lowercase());
    client
        .create_project(pb::CreateProjectRequest {
            project: Some(pb::NewProject {
                terminal_layout: Some(pb::ProjectTerminalLayout {
                    terminal_layout_id: selected,
                }),
                ..(&project).into()
            }),
            profile_id: None,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn layouts_compose_shared_setups_and_preserve_explicit_project_selection() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut actions = TerminalActionServiceClient::new(channel.clone());
    let mut projects = ProjectServiceClient::new(channel);
    let personal = actions
        .get_terminal_layouts(pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner()
        .default_terminal_layout_id;
    let keybar = actions
        .create_terminal_keybar(pb::CreateTerminalKeybarRequest {
            title: "work".into(),
            actions: vec![1, 2],
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_keybar_id;
    let work = create_layout(&mut actions, "work", keybar).await;
    let reading = create_layout(&mut actions, "reading", keybar).await;
    create_project_with_layout(&mut projects, home.path(), "AAA", None).await;
    create_project_with_layout(&mut projects, home.path(), "BBB", Some(personal)).await;
    actions
        .set_default_terminal_layout(pb::SetDefaultTerminalLayoutRequest {
            terminal_layout_id: work,
        })
        .await
        .unwrap();
    let catalog = projects
        .list_projects(pb::ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner()
        .projects;
    assert_eq!(
        catalog
            .iter()
            .find(|project| project.id == "AAA")
            .unwrap()
            .terminal_layout
            .as_ref()
            .unwrap()
            .terminal_layout_id,
        None
    );
    assert_eq!(
        catalog
            .iter()
            .find(|project| project.id == "BBB")
            .unwrap()
            .terminal_layout
            .as_ref()
            .unwrap()
            .terminal_layout_id,
        Some(personal)
    );
    assert_shared_setup_updates(&mut actions, keybar, work, reading).await;
    actions
        .delete_terminal_layout(pb::DeleteTerminalLayoutRequest {
            terminal_layout_id: personal,
        })
        .await
        .unwrap();
    let catalog = projects
        .list_projects(pb::ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner()
        .projects;
    assert!(catalog.iter().all(|project| {
        project
            .terminal_layout
            .as_ref()
            .unwrap()
            .terminal_layout_id
            .is_none()
    }));
    assert_eq!(
        actions
            .update_terminal_layout(pb::UpdateTerminalLayoutRequest {
                terminal_layout_id: reading,
                changes: Some(pb::TerminalLayoutChanges {
                    title: Some("work".into()),
                    ..Default::default()
                })
            })
            .await
            .unwrap_err()
            .code(),
        Code::AlreadyExists
    );
}

async fn assert_shared_setup_updates(
    actions: &mut TerminalActionServiceClient<Channel>,
    keybar: i64,
    work: i64,
    reading: i64,
) {
    actions
        .replace_terminal_keybar(pb::ReplaceTerminalKeybarRequest {
            terminal_keybar_id: keybar,
            title: Some("writing".into()),
            actions: vec![2, 3],
        })
        .await
        .unwrap();
    let layouts = actions
        .get_terminal_layouts(pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(layouts.default_terminal_layout_id, work);
    for id in [work, reading] {
        let layout = layouts
            .layouts
            .iter()
            .find(|layout| layout.terminal_layout_id == id)
            .unwrap()
            .configuration
            .as_ref()
            .unwrap();
        assert_eq!(layout.terminal_keybar_id, keybar);
        let saved = actions
            .get_terminal_keybar(pb::GetTerminalKeybarRequest {
                terminal_keybar_id: layout.terminal_keybar_id,
            })
            .await
            .unwrap()
            .into_inner()
            .keybar
            .unwrap();
        assert_eq!(saved.actions, [2, 3]);
    }
    assert_eq!(
        actions
            .delete_terminal_keybar(pb::DeleteTerminalKeybarRequest {
                terminal_keybar_id: keybar
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    assert_eq!(
        actions
            .delete_terminal_layout(pb::DeleteTerminalLayoutRequest {
                terminal_layout_id: work
            })
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
}

/// Each tool with the title of its layout, if it has one.
async fn tool_layouts(
    actions: &mut TerminalActionServiceClient<Channel>,
) -> Vec<(pb::TerminalTool, Option<String>)> {
    let catalog = actions
        .get_terminal_layouts(pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner();
    catalog
        .tool_layouts
        .iter()
        .map(|tool| {
            let title = tool.terminal_layout_id.map(|id| {
                catalog
                    .layouts
                    .iter()
                    .find(|layout| layout.terminal_layout_id == id)
                    .unwrap()
                    .configuration
                    .as_ref()
                    .unwrap()
                    .title
                    .clone()
            });
            (pb::TerminalTool::try_from(tool.tool).unwrap(), title)
        })
        .collect()
}

async fn set_tool_layout(
    actions: &mut TerminalActionServiceClient<Channel>,
    tool: pb::TerminalTool,
    terminal_layout_id: Option<i64>,
) -> Result<(), Status> {
    actions
        .set_terminal_tool_layout(pb::SetTerminalToolLayoutRequest {
            tool: tool.into(),
            terminal_layout_id,
        })
        .await
        .map(drop)
}

#[tokio::test]
async fn each_tool_keeps_its_layout_until_cleared_or_its_layout_is_deleted() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut actions = TerminalActionServiceClient::new(connect(server.port()).await);
    let personal = actions
        .get_terminal_layouts(pb::GetTerminalLayoutsRequest {})
        .await
        .unwrap()
        .into_inner()
        .default_terminal_layout_id;
    let seeded = |pwf: &str, gtl: Option<&str>| {
        vec![
            (pb::TerminalTool::Pwf, Some(pwf.to_owned())),
            (pb::TerminalTool::Gtl, gtl.map(str::to_owned)),
        ]
    };
    assert_eq!(tool_layouts(&mut actions).await, seeded("pwf", Some("gtl")));

    set_tool_layout(&mut actions, pb::TerminalTool::Pwf, Some(personal))
        .await
        .unwrap();
    set_tool_layout(&mut actions, pb::TerminalTool::Gtl, None)
        .await
        .unwrap();
    assert_eq!(tool_layouts(&mut actions).await, seeded("personal", None));

    let missing = set_tool_layout(&mut actions, pb::TerminalTool::Gtl, Some(9_999))
        .await
        .unwrap_err();
    assert_eq!(missing.code(), Code::NotFound, "{missing:?}");
    let unknown = set_tool_layout(&mut actions, pb::TerminalTool::Unspecified, Some(personal))
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Code::InvalidArgument, "{unknown:?}");

    let reading = create_layout(&mut actions, "reading", 1).await;
    set_tool_layout(&mut actions, pb::TerminalTool::Gtl, Some(reading))
        .await
        .unwrap();
    assert_eq!(
        tool_layouts(&mut actions).await,
        seeded("personal", Some("reading"))
    );
    actions
        .delete_terminal_layout(pb::DeleteTerminalLayoutRequest {
            terminal_layout_id: reading,
        })
        .await
        .unwrap();
    assert_eq!(tool_layouts(&mut actions).await, seeded("personal", None));
}
