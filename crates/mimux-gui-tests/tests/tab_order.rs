#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the tab row's drops and a tab menu's new session through the window shell against a
//! real server, as releasing a dragged tab or run and clicking the item do; see [`Fixture`] for
//! the profiles, projects, and sessions. `Work` shows `beta` of `BET`, then `alpha` of `ALP`.

use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_gui::window_shell::{
    RenderRequest, ShellCommand,
    tab_menu::{KillStep, TabMenuAction, TabMenuCommand},
};
use mimux_models::ProjectBeside;
use mimux_wire::pb;
use support::{
    desktop::{Fixture, row, shows, tab},
    local, project,
};

use crate::support;

/// Starts a new session in `session`'s project from its tab's menu and waits for its tab.
async fn new_session_after(fixture: &mut Fixture, session: &str, started: &str) {
    let id = tab(&fixture.window.shell, session).unwrap();
    let view = fixture
        .window
        .shell
        .tab_menu(id, KillStep::Offered)
        .unwrap();
    let command = view
        .items
        .iter()
        .find(|item| item.label.starts_with("New session in "))
        .and_then(|item| match item.action.clone()? {
            TabMenuAction::Run(command) => Some(command),
            TabMenuAction::AskKill => None,
        })
        .unwrap();
    assert_eq!(command, TabMenuCommand::NewSession(local(started)));
    fixture.window.shell.run_tab_menu_command(id, command);
    fixture
        .window
        .until("attached the new session", |shell| {
            shows(shell, started, &format!("ATTACHED {started}"))
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_run_moves_its_project_in_the_profile() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;

    fixture.window.shell.move_tabs(MoveDesktopTabs::Project {
        project: project("ALP"),
        beside: ProjectBeside::Before(project("BET")),
    });
    // The window shows the drop before the server answers.
    assert_eq!(row(&fixture.window.shell), ["alpha", "beta"]);

    let work = fixture.work;
    fixture.wait_for_saved_tabs(work, &["alpha", "beta"]).await;
    assert_eq!(fixture.profile_projects(work).await, ["ALP", "BET"]);
    fixture.window.quiet().await;
    assert_eq!(row(&fixture.window.shell), ["alpha", "beta"]);
    assert_eq!(fixture.window.shell.tab_move_failure(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_tab_reorders_its_project_and_new_sessions_open_after_their_tab() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let work = fixture.work;

    new_session_after(&mut fixture, "alpha", "alpha-1").await;
    fixture
        .wait_for_saved_tabs(work, &["beta", "alpha", "alpha-1"])
        .await;

    fixture.window.shell.move_tabs(MoveDesktopTabs::Tabs {
        project: project("ALP"),
        sessions: vec![local("alpha-1"), local("alpha")],
    });
    assert_eq!(row(&fixture.window.shell), ["beta", "alpha-1", "alpha"]);
    fixture
        .wait_for_saved_tabs(work, &["beta", "alpha-1", "alpha"])
        .await;

    // A new session opens right after the tab whose menu started it, not after alpha.
    new_session_after(&mut fixture, "alpha-1", "alpha-2").await;
    fixture
        .wait_for_saved_tabs(work, &["beta", "alpha-1", "alpha-2", "alpha"])
        .await;
    fixture
        .window
        .until("showed alpha-2 after alpha-1", |shell| {
            row(shell) == ["beta", "alpha-1", "alpha-2", "alpha"]
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_another_client_beat_returns_to_the_servers_order_and_says_why() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    fixture.window.quiet().await;

    fixture.window.shell.move_tabs(MoveDesktopTabs::Project {
        project: project("ALP"),
        beside: ProjectBeside::Before(project("BET")),
    });
    assert_eq!(row(&fixture.window.shell), ["alpha", "beta"]);
    // The desktop shows the drop, then waits on the window before it saves the move.
    let held = fixture.window.hold_render().await;
    assert!(matches!(held, RenderRequest::Tabs(_)));
    // Meanwhile another client adds Gamma to Work, whose saved tab joins Work's tabs.
    let mut profiles = fixture.client.profiles();
    fixture
        .window
        .during(
            profiles.add_profile_projects(pb::AddProfileProjectsRequest {
                profile_id: fixture.work,
                project_ids: vec!["GAM".to_owned()],
            }),
        )
        .await
        .unwrap();
    fixture.window.shell.handle(ShellCommand::Render(held));

    fixture
        .window
        .until("put the tabs back and said why", |shell| {
            shell.tab_move_failure().is_some() && row(shell) == ["beta", "alpha", "gamma"]
        })
        .await;
    assert_eq!(
        fixture.window.shell.tab_move_failure().unwrap().message,
        "moving alpha's tabs: another client changed the profile's projects first"
    );
    let work = fixture.work;
    assert_eq!(fixture.profile_projects(work).await, ["BET", "ALP", "GAM"]);
}
