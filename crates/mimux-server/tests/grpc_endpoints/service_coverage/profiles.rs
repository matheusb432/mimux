//! Covers the profile service, its file scope, and membership across project pauses.

use super::*;

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one server exercises every profile RPC in dependency order"
)]
async fn profile_service_rpcs_manage_profiles_and_follow_project_pauses() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut files = FileServiceClient::new(channel.clone());
    let mut projects = ProjectServiceClient::new(channel.clone());
    create_projects_one_and_two(&mut projects, home.path()).await;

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
                ..Default::default()
            }),
            update_mask: Some(FieldMask {
                paths: vec!["projects".to_owned()],
            }),
            preconditions: Some(ProfilePreconditions {
                projects: Some(ProfileProjectIds {
                    project_ids: vec!["TWO".to_owned(), "ONE".to_owned()],
                }),
                ..Default::default()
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

    projects
        .pause_project(PauseProjectRequest {
            selection: Some(mimux_wire::pb::pause_project_request::Selection::ProjectId(
                "TWO".to_owned(),
            )),
        })
        .await
        .unwrap();
    let already_paused = projects
        .pause_project(PauseProjectRequest {
            selection: Some(mimux_wire::pb::pause_project_request::Selection::ProjectId(
                "TWO".to_owned(),
            )),
        })
        .await
        .unwrap()
        .into_inner()
        .outcomes;
    assert_eq!(
        already_paused
            .iter()
            .map(|outcome| (outcome.project_id.as_str(), outcome.outcome()))
            .collect::<Vec<_>>(),
        [("TWO", mimux_wire::pb::ProjectStateOutcomeKind::Unchanged)]
    );
    let listed = profiles
        .list_profiles(ListProfilesRequest {})
        .await
        .unwrap()
        .into_inner();
    let active = profiles
        .get_active_profile(GetActiveProfileRequest {})
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(active.project_count, Some(2));
    assert_eq!(active.projects.len(), 1);
    assert_eq!(active.projects[0].project_id, "ONE");
    assert_eq!(listed.profiles, [active]);
    projects
        .resume_project(ResumeProjectRequest {
            selection: Some(
                mimux_wire::pb::resume_project_request::Selection::ProjectId("TWO".to_owned()),
            ),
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
}
