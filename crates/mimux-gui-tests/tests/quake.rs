#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the quake task and a window shell that keeps its own sessions against a real server, as
//! the quake window's tab row and list do; see [`Fixture`] for the profiles, projects, and
//! sessions.

use mimux_gui::{
    quake::list::{QuakeContext, QuakeList, QuakeListCommand, QuakeListEffect},
    window_shell::{
        WindowShell,
        palette::{PaletteCommand, PalettePage},
    },
};
use mimux_models::{HostSession, SessionName};
use support::desktop::{Controller, Fixture, keys, selected, shows, tab, type_into};

mod support;

fn local(name: &str) -> HostSession {
    HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
}

/// The quake's sessions in order, by their tab keys.
fn quake_keys(shell: &WindowShell) -> Vec<String> {
    keys(shell)
}

/// Runs a list command as the quake window does, applying its effect to the shell.
fn list_command(shell: &mut WindowShell, list: &mut QuakeList, command: QuakeListCommand) {
    let effect = list.command(command, &QuakeContext::from_shell(shell));
    match effect {
        Some(QuakeListEffect::SelectTab(id)) => shell.select(id),
        Some(QuakeListEffect::CloseTab(id)) => shell.close_by_user(id),
        Some(QuakeListEffect::Attach(session)) => shell.open_session(session),
        Some(QuakeListEffect::Start(host)) => shell.start_scratch(host),
        Some(QuakeListEffect::OpenPicker) => shell.request_picker(),
        None => {}
    }
}

/// Opens the list for keys, selects the row titled `title`, and runs it.
fn activate_row(shell: &mut WindowShell, list: &mut QuakeList, title: &str) {
    list_command(shell, list, QuakeListCommand::Toggle);
    let index = list
        .view(&QuakeContext::from_shell(shell))
        .unwrap()
        .rows
        .iter()
        .position(|row| row.title == title)
        .unwrap();
    list_command(shell, list, QuakeListCommand::Select(index));
    list_command(shell, list, QuakeListCommand::Activate);
}

async fn work_saved(fixture: &mut Fixture) -> Vec<String> {
    let profile = fixture.work;
    fixture.saved_tabs(profile).await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_quake_starts_a_scratch_session_and_leaves_profile_tabs_alone() {
    let mut fixture = Fixture::start_quake("").await;
    fixture
        .window
        .until("started and attached its scratch session", |shell| {
            quake_keys(shell) == ["quake:quake"] && shows(shell, "quake", "ATTACHED quake")
        })
        .await;
    let shell = &fixture.window.shell;
    assert_eq!(selected(shell), tab(shell, "quake"));
    assert!(shell.palette_view().is_none(), "the startup picker closed");
    assert!(
        fixture.tmux_calls().contains("new-session -d -s quake -c "),
        "{}",
        fixture.tmux_calls()
    );
    let row: Vec<_> = shell
        .tab_row()
        .into_iter()
        .map(|entry| (entry.label.primary, entry.selected))
        .collect();
    assert_eq!(row, [("quake".to_owned(), true)]);
    assert_eq!(
        QuakeList::default().view(&QuakeContext::from_shell(shell)),
        None
    );
    assert_eq!(work_saved(&mut fixture).await, ["beta", "alpha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_starts_closes_and_attaches_sessions_which_a_relaunch_restores() {
    let mut fixture = Fixture::start_quake("").await;
    fixture
        .window
        .until("attached its scratch session", |shell| {
            shows(shell, "quake", "ATTACHED quake")
        })
        .await;
    let mut list = QuakeList::default();

    activate_row(&mut fixture.window.shell, &mut list, "New session");
    fixture
        .window
        .until("started a second scratch session", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && selected(shell) == tab(shell, "quake-1")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    // Closing keeps the session running, so the list offers it again.
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::Toggle,
    );
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::CloseSession,
    );
    fixture
        .window
        .until("closed quake-1 and listed it as running", |shell| {
            quake_keys(shell) == ["quake:quake"]
                && shell.scratch_sessions().contains(&local("quake-1"))
        })
        .await;
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::Close,
    );
    activate_row(&mut fixture.window.shell, &mut list, "quake-1");
    fixture
        .window
        .until("attached quake-1 again", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("restored both sessions", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && selected(shell) == tab(shell, "quake")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    assert_eq!(
        fixture.tmux_calls().matches("new-session").count(),
        2,
        "the relaunch started nothing: {}",
        fixture.tmux_calls()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_session_leaves_the_quake_whose_list_then_stays_open() {
    let mut fixture = Fixture::start_quake("").await;
    fixture
        .window
        .until("attached its scratch session", |shell| {
            shows(shell, "quake", "ATTACHED quake")
        })
        .await;
    type_into(&fixture.window.shell, "quake", "exit\n");
    fixture
        .window
        .until("forgot the ended session", |shell| {
            quake_keys(shell).is_empty() && shell.retired()
        })
        .await;
    let list = QuakeList::default().view(&QuakeContext::from_shell(&fixture.window.shell));
    assert!(list.unwrap().pinned);

    // The stub keeps `quake` running after its attachment ended, so the new session takes the
    // next name.
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until(
            "restored nothing and started a new scratch session",
            |shell| {
                quake_keys(shell) == ["quake:quake-1"]
                    && shows(shell, "quake-1", "ATTACHED quake-1")
            },
        )
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picker_opens_project_sessions_without_saving_profile_tabs() {
    let mut fixture = Fixture::start_quake("").await;
    fixture
        .window
        .until("attached its scratch session", |shell| {
            shows(shell, "quake", "ATTACHED quake")
        })
        .await;
    let mut list = QuakeList::default();
    activate_row(
        &mut fixture.window.shell,
        &mut list,
        "Attach a running session",
    );
    fixture
        .window
        .until("showed the picker over the quake", |shell| {
            shell
                .palette_view()
                .is_some_and(|view| view.page == PalettePage::Sessions && !view.rows.is_empty())
        })
        .await;
    let shell = &mut fixture.window.shell;
    shell.palette_command(PaletteCommand::SetText("gamma".to_owned()));
    let row = shell
        .palette_view()
        .unwrap()
        .selected_row()
        .unwrap()
        .clone();
    assert_eq!(
        (row.title.text.as_str(), row.verb.as_str(), row.dimmed),
        ("gamma", "Attach", false),
        "a project outside Work opens as it is"
    );
    shell.palette_command(PaletteCommand::Activate);
    fixture
        .window
        .until("attached gamma in the quake", |shell| {
            shell.palette_view().is_none()
                && quake_keys(shell) == ["quake:quake", "quake:gamma"]
                && selected(shell) == tab(shell, "gamma")
                && shows(shell, "gamma", "ATTACHED gamma")
        })
        .await;
    assert_eq!(work_saved(&mut fixture).await, ["beta", "alpha"]);
    let profile = fixture.work;
    assert_eq!(fixture.profile_projects(profile).await, ["BET", "ALP"]);
}
