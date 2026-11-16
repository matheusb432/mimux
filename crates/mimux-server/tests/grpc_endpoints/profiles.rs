//! Covers profile project capacity and profile appearance validation and conflicts.

use super::*;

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
