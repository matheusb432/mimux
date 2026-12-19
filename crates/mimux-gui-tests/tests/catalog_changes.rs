#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! The session and quake windows following profile and project edits other clients make, with no
//! refresh asked for; see [`Fixture`] for the profiles, projects, and sessions.

use std::time::{Duration, Instant};

use mimux_gui::{
    server_link::ServerReach,
    window_shell::{WindowShell, tabs::NativeTabId},
};
use mimux_wire::pb;
use support::{
    desktop::{Fixture, keys, tab, type_into},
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

/// How far off the window's next attempt to reach the server is while the test changes the server
/// out of its sight, well beyond what that takes.
const UNSEEN_DURATION: Duration = Duration::from_millis(1500);

/// Stops the server, lets `change` change the fixture, and deletes the profile `Work` on the server
/// started again, all before the window reaches it.
async fn delete_work_while_disconnected(fixture: &mut Fixture, change: impl FnOnce(&Fixture)) {
    // The server's first answers are read before it stops, so nothing retries them later.
    fixture.window.quiet().await;
    let mut reach = fixture.access.link().reach();
    fixture.server.stop();
    let retry_at = fixture
        .window
        .during(async {
            loop {
                if let ServerReach::Lost { retry_at, .. } = reach.borrow_and_update().clone()
                    && retry_at > Instant::now() + UNSEEN_DURATION
                {
                    return retry_at;
                }
                reach.changed().await.unwrap();
            }
        })
        .await;
    change(fixture);
    fixture.server.start_again(fixture.executables.path());
    let client = fixture.server.client().await;
    client
        .profiles()
        .delete_profile(pb::DeleteProfileRequest {
            profile_id: fixture.work,
        })
        .await
        .unwrap();
    assert!(
        Instant::now() < retry_at,
        "the window may have reached the server before the profile was deleted"
    );
}

/// Whether the window shows the profile `Phone`.
fn shows_phone(shell: &WindowShell, phone: i64) -> bool {
    let profile = shell.status().profile_id;
    profile.is_some_and(|profile| *profile.as_ref() == phone)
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
async fn the_session_window_keeps_its_tabs_and_follows_catalog_edits_across_a_server_restart() {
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

    let tab_ids = |shell: &WindowShell| -> Vec<NativeTabId> {
        shell.tab_row().iter().map(|entry| entry.id).collect()
    };
    let restored = tab_ids(&fixture.window.shell);

    fixture.server.restart(fixture.executables.path());

    fixture
        .window
        .until("showed the desktop reconnecting", |shell| {
            !shell.status().connected && shell.status().message.starts_with("Reconnecting")
        })
        .await;
    fixture
        .window
        .until("reconnected", |shell| {
            shell.status().connected && tab(shell, "alpha").is_some()
        })
        .await;
    assert_eq!(keys(&fixture.window.shell), ["1:beta", "1:alpha"]);
    assert_eq!(tab_ids(&fixture.window.shell), restored);
    assert_eq!(fixture.saved_tabs(fixture.work).await, ["beta", "alpha"]);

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
            shell.status().connected && shows_phone(shell, phone)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_whose_profile_was_deleted_while_disconnected_moves_to_another() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    delete_work_while_disconnected(&mut fixture, |_| {}).await;
    let phone = fixture.phone;
    fixture
        .window
        .until("moved to the remaining profile", |shell| {
            shell.status().connected && shows_phone(shell, phone)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quake_whose_profile_was_deleted_while_disconnected_forgets_sessions_that_ended() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    type_into(&fixture.window.shell, "quake", "detach\n");
    fixture
        .window
        .until("stopped the detached session's tab", |shell| {
            shell.tab_row().iter().any(|entry| entry.stopped)
        })
        .await;
    delete_work_while_disconnected(&mut fixture, |fixture| {
        fixture.set_running("quake", false);
    })
    .await;
    let phone = fixture.phone;
    fixture
        .window
        .until("caught up on the remaining profile", |shell| {
            shell.status().connected && shows_phone(shell, phone) && tab(shell, "quake").is_none()
        })
        .await;
    assert_eq!(fixture.window.shell.status().message, "");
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
