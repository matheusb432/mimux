#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! The session and quake windows following profile and project edits other clients make, with no
//! refresh asked for; see [`Fixture`] for the profiles, projects, and sessions.

use mimux_gui::window_shell::WindowShell;
use mimux_wire::pb;
use support::{
    desktop::{Fixture, tab},
    project,
};

use crate::support;

fn profile_names(shell: &WindowShell) -> Vec<String> {
    let profiles = &shell.status().profiles;
    profiles
        .iter()
        .map(|profile| profile.name.clone())
        .collect()
}

/// The icon the catalog shows for the project of `session`.
fn session_icon(shell: &WindowShell, session: &str) -> Option<String> {
    let catalog = shell.catalog()?;
    let entry = catalog
        .sessions
        .iter()
        .find(|entry| entry.session == support::local(session))?;
    Some(entry.appearance.icon().as_str().to_owned())
}

/// The icon of the first tab of the project `id`.
fn tab_icon(shell: &WindowShell, id: &str) -> Option<String> {
    let id = project(id);
    let mut shown = shell
        .tab_row()
        .into_iter()
        .filter_map(|entry| entry.project);
    let project = shown.find(|shown| shown.id == id)?;
    Some(project.appearance.icon().as_str().to_owned())
}

async fn set_icon(fixture: &mut Fixture, project: &str, icon: &str) {
    let mut projects = fixture.client.projects();
    fixture
        .window
        .during(
            projects.set_project_appearance(pb::SetProjectAppearanceRequest {
                project_id: project.to_owned(),
                icon: icon.to_owned(),
                color_override: None,
                terminal_tab_title: pb::ProjectTerminalTabTitle::IconSessionName.into(),
            }),
        )
        .await
        .unwrap();
}

async fn create_profile(fixture: &mut Fixture, name: &str) {
    let mut profiles = fixture.client.profiles();
    fixture
        .window
        .during(profiles.create_profile(pb::CreateProfileRequest {
            profile_name: name.to_owned(),
        }))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_window_shows_other_clients_edits_also_after_a_server_restart() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;

    set_icon(&mut fixture, "ALP", "rocket").await;
    fixture
        .window
        .until("drew alpha's tab with its new icon", |shell| {
            tab_icon(shell, "ALP").as_deref() == Some("rocket")
        })
        .await;
    create_profile(&mut fixture, "Travel").await;
    fixture
        .window
        .until("listed the new profile", |shell| {
            profile_names(shell).contains(&"Travel".to_owned())
        })
        .await;

    let executables = fixture.executables.path().to_owned();
    fixture.server.restart(&executables);
    fixture
        .window
        .until("reconnected", |shell| {
            shell.status().connected && tab(shell, "alpha").is_some()
        })
        .await;
    set_icon(&mut fixture, "ALP", "anchor").await;
    fixture
        .window
        .until("follows edits again", |shell| {
            session_icon(shell, "alpha").as_deref() == Some("anchor")
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_whose_profile_another_client_deletes_moves_to_another() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let (work, phone) = (fixture.work, fixture.phone);
    let mut profiles = fixture.client.profiles();
    fixture
        .window
        .during(profiles.delete_profile(pb::DeleteProfileRequest { profile_id: work }))
        .await
        .unwrap();
    fixture
        .window
        .until("moved to the remaining profile", |shell| {
            shell.status().connected
                && shell
                    .status()
                    .profile_id
                    .is_some_and(|profile| *profile.as_ref() == phone)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quake_window_shows_other_clients_edits() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;

    set_icon(&mut fixture, "ALP", "rocket").await;
    create_profile(&mut fixture, "Travel").await;
    fixture
        .window
        .until("lists both edits", |shell| {
            session_icon(shell, "alpha").as_deref() == Some("rocket")
                && profile_names(shell).contains(&"Travel".to_owned())
        })
        .await;
}
