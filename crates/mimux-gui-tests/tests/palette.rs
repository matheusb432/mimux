#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the session palette through the window shell against a real server, as the GTK window
//! forwards keys to it; see [`Fixture`] for the profiles, projects, and sessions.

use mimux_gui::window_shell::{
    WindowShell,
    palette::{HostChip, Notice, PaletteCommand, PalettePage, PaletteRow, PaletteView, RowKey},
};
use support::{
    desktop::{Fixture, keys, selected, shows, tab},
    write_executable,
};

use crate::support;

/// Asks for the palette and waits until it lists the profile's sessions.
async fn open_palette(fixture: &mut Fixture, page: PalettePage) {
    fixture.window.shell.request_palette(page);
    fixture
        .window
        .until("showed the palette's rows", |shell| {
            shell
                .palette_view()
                .is_some_and(|view| view.page == page && !view.rows.is_empty())
        })
        .await;
}

fn view(shell: &WindowShell) -> PaletteView {
    shell.palette_view().unwrap()
}

fn command(fixture: &mut Fixture, command: PaletteCommand) {
    fixture.window.shell.palette_command(command);
}

fn search(fixture: &mut Fixture, text: &str) {
    command(fixture, PaletteCommand::SetText(text.to_owned()));
}

/// Selects the first row `accept` matches.
fn select(fixture: &mut Fixture, accept: impl Fn(&PaletteRow) -> bool) {
    let index = view(&fixture.window.shell)
        .rows
        .iter()
        .position(accept)
        .unwrap();
    command(fixture, PaletteCommand::Select(index));
}

fn selected_row(shell: &WindowShell) -> PaletteRow {
    view(shell).selected_row().unwrap().clone()
}

fn notice(shell: &WindowShell) -> Option<Notice> {
    shell.palette_view().and_then(|view| view.notice)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_palette_starts_switches_closes_and_attaches_sessions() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let beta = tab(&fixture.window.shell, "beta");

    open_palette(&mut fixture, PalettePage::Sessions).await;
    let shell = &fixture.window.shell;
    assert_eq!(selected(shell), beta, "the palette shows over beta's tab");
    assert!(shows(shell, "beta", "ATTACHED beta"));
    search(&mut fixture, "alpha-1");
    let row = selected_row(&fixture.window.shell);
    assert_eq!(
        (row.title.text.as_str(), row.verb.as_str()),
        ("New alpha-1", "Start session")
    );
    command(&mut fixture, PaletteCommand::Activate);

    fixture
        .window
        .until("started alpha-1 in its own tab", |shell| {
            shell.palette_view().is_none()
                && selected(shell) == tab(shell, "alpha-1")
                && shows(shell, "alpha-1", "ATTACHED alpha-1")
        })
        .await;
    assert!(
        fixture
            .tmux_calls()
            .contains("new-session -d -s alpha-1 -c "),
        "{}",
        fixture.tmux_calls()
    );
    // A new session's tab goes after its project's other tabs.
    fixture
        .wait_for_saved_tabs(fixture.work, &["beta", "alpha", "alpha-1"])
        .await;

    open_palette(&mut fixture, PalettePage::Sessions).await;
    search(&mut fixture, "beta");
    assert_eq!(selected_row(&fixture.window.shell).verb, "Switch to tab");
    command(&mut fixture, PaletteCommand::Activate);
    let shell = &fixture.window.shell;
    assert!(shell.palette_view().is_none());
    assert_eq!(selected(shell), beta);

    open_palette(&mut fixture, PalettePage::Sessions).await;
    search(&mut fixture, "alpha");
    assert_eq!(selected_row(&fixture.window.shell).title.text, "alpha");
    command(&mut fixture, PaletteCommand::CloseTab);
    fixture
        .window
        .until("closed alpha's tab", |shell| tab(shell, "alpha").is_none())
        .await;
    fixture
        .wait_for_saved_tabs(fixture.work, &["beta", "alpha-1"])
        .await;
    assert!(!fixture.tmux_calls().contains("kill-session"));
    fixture
        .window
        .until("offered to attach alpha", |shell| {
            shell
                .palette_view()
                .and_then(|view| view.selected_row().map(|row| row.verb.clone()))
                .is_some_and(|verb| verb == "Attach")
        })
        .await;
    command(&mut fixture, PaletteCommand::Activate);
    fixture
        .window
        .until("attached alpha again", |shell| {
            shell.palette_view().is_none() && shows(shell, "alpha", "ATTACHED alpha")
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn killing_asks_inline_then_ends_the_session_and_its_tab() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open_palette(&mut fixture, PalettePage::Sessions).await;
    search(&mut fixture, "beta");

    command(&mut fixture, PaletteCommand::Kill);
    let kill = view(&fixture.window.shell).kill.unwrap();
    assert_eq!(kill.title, "Kill beta on this machine?");
    assert!(!fixture.tmux_calls().contains("kill-session"));
    command(&mut fixture, PaletteCommand::Activate);

    fixture
        .window
        .until("killed beta", |shell| {
            notice(shell) == Some(Notice::Success("Killed beta.".to_owned()))
                && tab(shell, "beta").is_none()
        })
        .await;
    assert!(fixture.tmux_calls().contains("kill-session -t =beta"));
    fixture.wait_for_saved_tabs(fixture.work, &["alpha"]).await;
    fixture
        .window
        .until("offered to start beta again", |shell| {
            view(shell)
                .rows
                .iter()
                .any(|row| row.title.text == "New beta" && row.verb == "Start session")
        })
        .await;
    assert_eq!(keys(&fixture.window.shell), ["1:alpha", "settings"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outside_project_joins_the_profile_when_its_session_opens() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open_palette(&mut fixture, PalettePage::Sessions).await;
    search(&mut fixture, "gamma");
    let row = selected_row(&fixture.window.shell);
    assert!(row.dimmed);
    assert_eq!(row.verb, "Add & open");
    assert!(row.detail.text.ends_with("outside this profile"));

    command(&mut fixture, PaletteCommand::Activate);

    fixture
        .window
        .until("opened gamma", |shell| {
            shell.palette_view().is_none() && shows(shell, "gamma", "ATTACHED gamma")
        })
        .await;
    assert_eq!(
        fixture.profile_projects(fixture.work).await,
        ["BET", "ALP", "GAM"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_palette_saves_project_membership_and_switches_profiles() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open_palette(&mut fixture, PalettePage::Profiles).await;
    select(&mut fixture, |row| row.title.text == "Work");
    assert_eq!(selected_row(&fixture.window.shell).verb, "In use");
    command(&mut fixture, PaletteCommand::EditProjects);
    fixture
        .window
        .until("loaded Work's projects", |shell| {
            view(shell)
                .rows
                .iter()
                .filter(|row| matches!(row.key, RowKey::Project(_)))
                .count()
                == 3
        })
        .await;
    search(&mut fixture, "gam");
    assert_eq!(selected_row(&fixture.window.shell).verb, "Add");
    command(&mut fixture, PaletteCommand::Activate);
    command(&mut fixture, PaletteCommand::SaveProjects);

    fixture
        .window
        .until("saved Work's projects", |shell| {
            notice(shell) == Some(Notice::Success("Saved Work's projects.".to_owned()))
        })
        .await;
    assert_eq!(view(&fixture.window.shell).page, PalettePage::Profiles);
    assert_eq!(
        fixture.profile_projects(fixture.work).await,
        ["BET", "ALP", "GAM"]
    );

    select(&mut fixture, |row| row.title.text == "Phone");
    command(&mut fixture, PaletteCommand::Activate);
    fixture
        .window
        .until("switched to Phone", |shell| {
            shell.status().profile_name() == Some("Phone")
                && tab(shell, "gamma").is_some()
                && tab(shell, "alpha").is_none()
        })
        .await;
    assert_eq!(
        view(&fixture.window.shell).page,
        PalettePage::Sessions,
        "the palette returns to the new profile's sessions"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dormant_host_stays_out_of_offers_and_is_inspectable_by_name() {
    let mut fixture = Fixture::start_with(
        |executables| {
            write_executable(
                executables,
                "ssh",
                "#!/bin/bash\necho 'mimux: the server is not running' >&2\nexit 5\n",
            );
        },
        "[remote]\nhosts = [\"rig\"]\n",
    )
    .await;
    fixture.restored().await;
    open_palette(&mut fixture, PalettePage::Sessions).await;
    search(&mut fixture, "rig");
    fixture
        .window
        .until("listed rig as up but not answering", |shell| {
            view(shell).rows.iter().any(|row| {
                row.section == mimux_gui::window_shell::palette::PaletteSection::Hosts
                    && row.detail.text.starts_with("On, Mimux not answering")
            })
        })
        .await;
    let row = selected_row(&fixture.window.shell);
    assert_eq!(row.title.text, "rig");
    assert_eq!(row.verb, "Retry");
    assert_eq!(
        row.detail.text, "On, Mimux not answering · Never reached",
        "a login that ran a stopped Mimux comes from a machine that is up"
    );
    search(&mut fixture, "alpha");
    assert!(
        view(&fixture.window.shell)
            .rows
            .iter()
            .all(|row| !matches!(&row.host,
        Some(HostChip::Remote { host, .. }) if host.text == "rig"))
    );
    search(&mut fixture, "rig");
    command(&mut fixture, PaletteCommand::ToggleHostDiagnostics);
    assert!(
        selected_row(&fixture.window.shell)
            .detail
            .text
            .contains("the server is not running")
    );
    command(&mut fixture, PaletteCommand::Activate);
    assert!(!view(&fixture.window.shell).pending);
}
