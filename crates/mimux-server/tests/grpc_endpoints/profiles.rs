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
                ..Default::default()
            }),
            update_mask: Some(FieldMask {
                paths: vec!["projects".to_owned()],
            }),
            preconditions: Some(ProfilePreconditions {
                projects: Some(ProfileProjectIds {
                    project_ids: project_ids[..30].to_vec(),
                }),
                ..Default::default()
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

fn rename_request(profile_id: i64, observed: &str, replacement: &str) -> UpdateProfileRequest {
    UpdateProfileRequest {
        profile_id,
        changes: Some(ProfileChanges {
            name: Some(replacement.to_owned()),
            ..Default::default()
        }),
        update_mask: Some(FieldMask {
            paths: vec!["name".to_owned()],
        }),
        preconditions: Some(ProfilePreconditions {
            name: Some(observed.to_owned()),
            ..Default::default()
        }),
    }
}

async fn create_profile(client: &mut ProfileServiceClient<Channel>, name: &str) -> i64 {
    client
        .create_profile(CreateProfileRequest {
            profile_name: name.to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id
}

async fn profile_names(client: &mut ProfileServiceClient<Channel>) -> Vec<String> {
    client
        .list_profiles(ListProfilesRequest {})
        .await
        .unwrap()
        .into_inner()
        .profiles
        .into_iter()
        .map(|profile| profile.name)
        .collect()
}

#[tokio::test]
async fn profile_rename_rpc_keeps_the_profile_and_reports_taken_and_changed_names() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = ProfileServiceClient::new(connect(server.port()).await);
    let work = create_profile(&mut client, "work").await;
    let personal = create_profile(&mut client, "personal").await;
    client
        .set_active_profile(SetActiveProfileRequest { profile_id: work })
        .await
        .unwrap();

    for _ in 0..2 {
        client
            .update_profile(rename_request(work, "work", " job "))
            .await
            .unwrap();
    }
    assert_eq!(profile_names(&mut client).await, ["job", "personal"]);
    let active = client
        .get_active_profile(GetActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!((active.profile_id, active.name.as_str()), (work, "job"));

    let taken = client
        .update_profile(rename_request(personal, "personal", "job"))
        .await
        .unwrap_err();
    assert_eq!(taken.code(), Code::AlreadyExists);
    assert_eq!(detail(&taken).reason(), ErrorReason::ProfileAlreadyExists);
    assert_eq!(detail(&taken).profile_name.as_deref(), Some("job"));

    let stale = client
        .update_profile(rename_request(work, "work", "office"))
        .await
        .unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    assert_eq!(detail(&stale).reason(), ErrorReason::ProfileNameConflict);

    let missing = client
        .update_profile(rename_request(personal + 1, "work", "office"))
        .await
        .unwrap_err();
    assert_eq!(detail(&missing).reason(), ErrorReason::ProfileNotFound);

    let rename = rename_request(work, "job", "office");
    for invalid in [
        rename_request(work, "job", "  "),
        UpdateProfileRequest {
            preconditions: None,
            ..rename.clone()
        },
        UpdateProfileRequest {
            update_mask: Some(FieldMask { paths: Vec::new() }),
            ..rename.clone()
        },
        UpdateProfileRequest {
            update_mask: Some(FieldMask {
                paths: vec!["name".to_owned(), "name".to_owned()],
            }),
            ..rename.clone()
        },
        UpdateProfileRequest {
            update_mask: Some(FieldMask {
                paths: vec!["appearance".to_owned()],
            }),
            ..rename
        },
    ] {
        let error = client.update_profile(invalid).await.unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
    }
    assert_eq!(profile_names(&mut client).await, ["job", "personal"]);
}

#[tokio::test]
async fn profile_update_rpc_applies_a_name_and_projects_together_or_neither() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    projects
        .create_project(support::create_project_request(&support::new_project(
            "ONE",
            "One",
            home.path().join("one"),
            "one",
        )))
        .await
        .unwrap();
    let mut client = ProfileServiceClient::new(channel);
    let profile_id = create_profile(&mut client, "work").await;
    let project_ids = |ids: &[&str]| {
        Some(ProfileProjectIds {
            project_ids: ids.iter().map(ToString::to_string).collect(),
        })
    };
    let update = |projects_observed: &[&str]| UpdateProfileRequest {
        profile_id,
        changes: Some(ProfileChanges {
            name: Some("job".to_owned()),
            projects: project_ids(&["ONE"]),
        }),
        update_mask: Some(FieldMask {
            paths: vec!["name".to_owned(), "projects".to_owned()],
        }),
        preconditions: Some(ProfilePreconditions {
            name: Some("work".to_owned()),
            projects: project_ids(projects_observed),
        }),
    };

    let stale = client.update_profile(update(&["TWO"])).await.unwrap_err();
    assert_eq!(detail(&stale).reason(), ErrorReason::ProjectOrderConflict);
    assert_eq!(profile_names(&mut client).await, ["work"]);

    client.update_profile(update(&[])).await.unwrap();
    let profile = client
        .get_profile(GetProfileRequest { profile_id })
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(profile.name, "job");
    assert_eq!(profile.projects[0].project_id, "ONE");
}
