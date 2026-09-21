use mimux_wire::pb;

use super::*;

#[tokio::test]
async fn project_creation_in_a_profile_is_atomic_and_preserves_membership_order() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let mut projects = ProjectServiceClient::new(channel);
    profiles
        .ensure_active_profile(pb::EnsureActiveProfileRequest {})
        .await
        .unwrap();
    let profile = profiles
        .get_active_profile(GetActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    let creation = |index, profile_id| pb::CreateProjectRequest {
        project_id: numbered_project_id(index),
        display_name: format!("Project {index}"),
        directory: home
            .path()
            .join(format!("project-{index}"))
            .to_string_lossy()
            .into_owned(),
        mux_session_name: format!("project-{index}"),
        profile_id: Some(profile_id),
        file_ignore_mode: pb::ProjectFileIgnoreMode::GitIgnore.into(),
        ..Default::default()
    };
    let missing = projects
        .create_project(creation(0, i64::MAX))
        .await
        .unwrap_err();
    assert_eq!(missing.code(), Code::NotFound);
    assert!(
        projects
            .list_projects(ListProjectsRequest {})
            .await
            .unwrap()
            .into_inner()
            .projects
            .is_empty()
    );
    for index in 0..30 {
        projects
            .create_project(creation(index, profile.profile_id))
            .await
            .unwrap();
    }
    let full = projects
        .create_project(creation(30, profile.profile_id))
        .await
        .unwrap_err();
    assert_eq!(full.code(), Code::ResourceExhausted);
    assert_eq!(
        detail(&full).reason,
        ErrorReason::ProfileProjectLimitReached as i32
    );
    let saved = profiles
        .get_profile(GetProfileRequest {
            profile_id: profile.profile_id,
        })
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(
        saved
            .projects
            .into_iter()
            .map(|project| project.project_id)
            .collect::<Vec<_>>(),
        (0..30).map(numbered_project_id).collect::<Vec<_>>()
    );
    let catalog = projects
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner()
        .projects;
    assert_eq!(catalog.len(), 30);
    let repeated = profiles
        .ensure_active_profile(pb::EnsureActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(repeated.profile_id, saved.profile_id);
    assert_eq!(saved.name, "Default");
    assert_eq!(saved.file_filter, pb::ProfileFileFilter::AllFiles as i32);
    assert!(
        !catalog
            .iter()
            .any(|project| project.id == numbered_project_id(30))
    );
}

#[tokio::test]
async fn profile_layout_updates_detect_conflicts_and_deleted_layouts_restore_inheritance() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let mut layouts = TerminalActionServiceClient::new(channel);
    profiles
        .create_profile(CreateProfileRequest {
            profile_name: "Existing work".into(),
        })
        .await
        .unwrap();
    profiles
        .ensure_active_profile(pb::EnsureActiveProfileRequest {})
        .await
        .unwrap();
    let profile = profiles
        .get_active_profile(GetActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(profile.terminal_layout_id, None);
    assert_eq!(profile.name, "Existing work");
    let layout = layouts
        .create_terminal_layout(pb::CreateTerminalLayoutRequest {
            configuration: Some(pb::TerminalLayoutConfiguration {
                title: "Work".into(),
                icon: "terminal".into(),
                color: "#f47700".into(),
                cmd_palette_menu_id: 1,
                terminal_keybar_id: 1,
                terminal_controls_id: 1,
            }),
        })
        .await
        .unwrap()
        .into_inner()
        .terminal_layout_id;
    let update = |selected, observed| pb::UpdateProfileTerminalLayoutRequest {
        profile_id: profile.profile_id,
        terminal_layout: Some(pb::ProfileTerminalLayout {
            terminal_layout_id: selected,
        }),
        terminal_layout_observed: Some(pb::ProfileTerminalLayout {
            terminal_layout_id: observed,
        }),
    };
    profiles
        .update_profile_terminal_layout(update(Some(layout), None))
        .await
        .unwrap();
    // Replaying a committed selection succeeds without overwriting another field.
    profiles
        .update_profile_terminal_layout(update(Some(layout), None))
        .await
        .unwrap();
    let conflict = profiles
        .update_profile_terminal_layout(update(None, None))
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), Code::Aborted);
    assert_eq!(
        detail(&conflict).reason,
        ErrorReason::ProfileLayoutConflict as i32
    );
    let missing = profiles
        .update_profile_terminal_layout(update(Some(i64::MAX), Some(layout)))
        .await
        .unwrap_err();
    assert_eq!(missing.code(), Code::NotFound);
    assert_eq!(
        profiles
            .get_active_profile(GetActiveProfileRequest {})
            .await
            .unwrap()
            .into_inner()
            .profile
            .unwrap()
            .terminal_layout_id,
        Some(layout)
    );
    layouts
        .delete_terminal_layout(pb::DeleteTerminalLayoutRequest {
            terminal_layout_id: layout,
        })
        .await
        .unwrap();
    let saved = profiles
        .get_profile(GetProfileRequest {
            profile_id: profile.profile_id,
        })
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(saved.terminal_layout_id, None);
}
