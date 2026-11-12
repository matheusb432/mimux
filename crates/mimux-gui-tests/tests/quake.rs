#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the quake task and a window shell that keeps its own sessions against a real server, as
//! the quake window's tab row and list do; see [`Fixture`] for the profiles, projects, and
//! sessions.

use std::path::Path;

use mimux_gui::{
    quake::{
        list::{Machine, QuakeContext, QuakeList, QuakeListCommand, QuakeRow, QuakeSection},
        sessions::QUAKE_SESSIONS_MAX,
    },
    summon_context::{SummonContext, SummonTab},
    tab_terminal::AttachmentState,
    window_shell::{
        WindowShell,
        palette::{PaletteCommand, PalettePage},
        row::TabLabel,
    },
};
use mimux_models::{HostSession, RemoteHost, RemoteHostListing, SessionName, agents::SessionMark};
use mimux_wire::pb;
use support::{
    desktop::{
        Controller, Fixture, keys, panes_listing, refusable_listing, selected, shows, tab,
        type_into,
    },
    lines, local, project, remote_host,
};

use crate::support;

/// The shown tab the quake offers the Ask window.
fn summoned_tab(shell: &WindowShell) -> Option<SummonTab> {
    SummonContext::from_shell(shell, true).tab
}

/// The quake's sessions in order, by their tab keys.
fn quake_keys(shell: &WindowShell) -> Vec<String> {
    keys(shell)
}

/// Opens or closes the list as `toggle_command_palette` does.
fn toggle_list(shell: &mut WindowShell, list: &mut QuakeList) {
    list_command(shell, list, QuakeListCommand::Toggle);
}

/// Runs a list command as the quake window does, applying its effect to the shell.
fn list_command(shell: &mut WindowShell, list: &mut QuakeList, command: QuakeListCommand) {
    if let Some(effect) = list.command(command, &QuakeContext::from_shell(shell)) {
        effect.apply(shell);
    }
}

/// Whether the tab of `session` shows that its terminal stopped.
fn stopped(shell: &WindowShell, session: &str) -> bool {
    shell
        .tab_row()
        .iter()
        .any(|entry| entry.label.primary == session && entry.stopped)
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

/// The folder the stub multiplexer started `session` in, if it started it.
fn started_in(fixture: &Fixture, session: &str) -> Option<String> {
    let prefix = format!("new-session -d -s {session} -c ");
    fixture
        .tmux_calls()
        .lines()
        .find_map(|call| call.strip_prefix(&prefix).map(str::to_owned))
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
    assert_eq!(
        summoned_tab(shell),
        Some(SummonTab {
            session: local("quake"),
            project: None,
        }),
        "the Ask window hears of the scratch session outside every project"
    );
    assert_eq!(work_saved(&mut fixture).await, ["beta", "alpha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_starts_closes_and_attaches_sessions_which_a_relaunch_restores() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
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
    toggle_list(&mut fixture.window.shell, &mut list);
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::CloseSession,
    );
    fixture
        .window
        .until("closed quake-1 and listed it as running", |shell| {
            quake_keys(shell) == ["quake:quake"]
                && shell
                    .sessions_outside_projects()
                    .contains(&local("quake-1"))
        })
        .await;
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::Close,
    );
    activate_row(&mut fixture.window.shell, &mut list, "quake-1");
    // Its tab can attach before the quake focuses it, and a relaunch before then would rightly
    // show quake, the session the window showed last.
    fixture
        .window
        .until("attached and showed quake-1 again", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && selected(shell) == tab(shell, "quake-1")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("restored both sessions on the one shown last", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && selected(shell) == tab(shell, "quake-1")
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
async fn a_relaunch_opens_its_sessions_on_the_one_shown_last_before_its_task_answers() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    activate_row(&mut fixture.window.shell, &mut list, "New session");
    fixture
        .window
        .until("showed a second scratch session", |shell| {
            selected(shell) == tab(shell, "quake-1") && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    fixture.relaunch(Controller::Quake).await;
    // The window has answered none of the task's requests yet.
    let shell = &fixture.window.shell;
    assert_eq!(quake_keys(shell), ["quake:quake", "quake:quake-1"]);
    let opened: Vec<_> = ["quake", "quake-1"]
        .into_iter()
        .map(|session| tab(shell, session).unwrap())
        .collect();
    assert_eq!(selected(shell), Some(opened[1]));
    assert!(shell.palette_view().is_none(), "the startup picker closed");
    assert!(
        opened.iter().all(|id| shell.terminal(*id).is_some()),
        "every terminal started"
    );
    fixture
        .window
        .until("attached both sessions", |shell| {
            shows(shell, "quake", "ATTACHED quake") && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    let shell = &fixture.window.shell;
    let kept: Vec<_> = ["quake", "quake-1"]
        .into_iter()
        .map(|session| tab(shell, session).unwrap())
        .collect();
    assert_eq!(kept, opened, "the task kept the tabs the launch opened");
    assert_eq!(selected(shell), Some(opened[1]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detached_session_keeps_its_tab_until_it_ends_and_its_list_then_stays_open() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    // The stub keeps `quake` running after its client detached.
    type_into(&fixture.window.shell, "quake", "detach\n");
    fixture
        .window
        .until("kept the detached session's tab, stopped", |shell| {
            quake_keys(shell) == ["quake:quake"] && stopped(shell, "quake")
        })
        .await;

    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("restored the detached session and attached it", |shell| {
            quake_keys(shell) == ["quake:quake"]
                && !stopped(shell, "quake")
                && shows(shell, "quake", "ATTACHED quake")
        })
        .await;

    type_into(&fixture.window.shell, "quake", "detach\n");
    fixture
        .window
        .until("stopped again", |shell| stopped(shell, "quake"))
        .await;
    let id = tab(&fixture.window.shell, "quake").unwrap();
    fixture.window.shell.reopen(id);
    fixture
        .window
        .until("reopened the session in a fresh tab", |shell| {
            quake_keys(shell) == ["quake:quake"]
                && !stopped(shell, "quake")
                && shows(shell, "quake", "ATTACHED quake")
        })
        .await;

    fixture.set_running("quake", false);
    type_into(&fixture.window.shell, "quake", "exit\n");
    fixture
        .window
        .until("forgot the ended session", |shell| {
            quake_keys(shell).is_empty() && shell.retired()
        })
        .await;
    let list = QuakeList::default().view(&QuakeContext::from_shell(&fixture.window.shell));
    assert!(list.unwrap().pinned);

    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until(
            "restored nothing and started a new scratch session",
            |shell| quake_keys(shell) == ["quake:quake"] && shows(shell, "quake", "ATTACHED quake"),
        )
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_request_stays_named_while_a_terminal_stops() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let gone = project("GON");
    fixture.window.shell.start_project_shell(gone, None, None);
    let failure = "project GON no longer exists";
    fixture
        .window
        .until("named the failure", |shell| {
            shell.status().message.contains(failure)
        })
        .await;

    type_into(&fixture.window.shell, "quake", "detach\n");
    fixture
        .window
        .until("stopped the detached session's tab", |shell| {
            stopped(shell, "quake")
        })
        .await;
    fixture.window.quiet().await;
    assert!(
        fixture.window.shell.status().message.contains(failure),
        "{:?}",
        fixture.window.shell.status().message
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_server_reconnects_the_quake_with_its_sessions_and_requests_work_again() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;

    fixture.server.restart(fixture.executables.path());
    fixture
        .window
        .until("showed the quake reconnecting", |shell| {
            !shell.status().connected && shell.status().message.starts_with("Reconnecting")
        })
        .await;
    fixture
        .window
        .until("reconnected", |shell| {
            shell.status().connected && shell.status().message.is_empty()
        })
        .await;
    assert_eq!(quake_keys(&fixture.window.shell), ["quake:quake"]);

    fixture.window.shell.start_scratch(None, None);
    fixture
        .window
        .until("started a session over the new connection", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_reconnect_stays_named_and_is_retried_until_the_quake_reconnects() {
    let mut fixture = Fixture::start_quake_with(refusable_listing, "").await;
    fixture.quake_attached().await;

    fixture.refuse_listing(true);
    fixture.server.restart(fixture.executables.path());
    fixture
        .window
        .until("named the failed reconnect", |shell| {
            !shell.status().connected
                && shell
                    .status()
                    .message
                    .contains("terminal sessions are unavailable")
        })
        .await;
    fixture.refuse_listing(false);
    fixture
        .window
        .until("reconnected once a retry listed the sessions", |shell| {
            shell.status().connected && shell.status().message.is_empty()
        })
        .await;
    assert_eq!(quake_keys(&fixture.window.shell), ["quake:quake"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_quake_starts_no_session_it_could_not_hold() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    for index in 1..QUAKE_SESSIONS_MAX {
        let name = format!("held-{index}");
        fixture.set_running(&name, true);
        fixture.window.shell.open_session(local(&name));
    }
    fixture
        .window
        .until("filled the quake", |shell| {
            quake_keys(shell).len() == QUAKE_SESSIONS_MAX
        })
        .await;

    fixture.window.shell.start_scratch(None, None);
    fixture
        .window
        .until("said the quake is full", |shell| {
            shell.status().message.contains("close one first")
        })
        .await;
    assert!(
        !fixture.tmux_calls().contains("new-session -d -s quake-1 "),
        "{}",
        fixture.tmux_calls()
    );
    assert_eq!(quake_keys(&fixture.window.shell).len(), QUAKE_SESSIONS_MAX);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_attaches_and_kills_sessions_outside_every_project() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    fixture.set_running("notes", true);
    fixture.set_running("scratch-notes", true);
    let mut list = QuakeList::default();
    toggle_list(&mut fixture.window.shell, &mut list);
    fixture
        .window
        .until("listed the session outside every project", |shell| {
            shell.sessions_outside_projects().contains(&local("notes"))
        })
        .await;
    let outside = fixture.window.shell.sessions_outside_projects().to_vec();
    assert!(
        !outside.contains(&local("scratch-notes")) && !outside.contains(&local("alpha")),
        "companions and project sessions stay out: {outside:?}"
    );
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::Close,
    );
    activate_row(&mut fixture.window.shell, &mut list, "notes");
    fixture
        .window
        .until("attached notes", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:notes"]
                && shows(shell, "notes", "ATTACHED notes")
        })
        .await;

    toggle_list(&mut fixture.window.shell, &mut list);
    list_command(&mut fixture.window.shell, &mut list, QuakeListCommand::Kill);
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::Activate,
    );
    fixture
        .window
        .until("killed notes and closed its tab", |shell| {
            quake_keys(shell) == ["quake:quake"]
                && !shell.sessions_outside_projects().contains(&local("notes"))
        })
        .await;
    assert!(
        fixture.tmux_calls().contains("kill-session -t =notes"),
        "{}",
        fixture.tmux_calls()
    );
}

/// Titles `quake`, which runs `vim`, `notes.md` in this machine's pane scans.
fn titled_quake(executables: &Path) {
    panes_listing(executables, r"printf '%%7\tquake\t1\tvim\tnotes.md\n'");
}

#[tokio::test(flavor = "multi_thread")]
async fn tabs_follow_the_shared_tab_title_setting() {
    let mut fixture = Fixture::start_quake_with(titled_quake, "").await;
    fixture.quake_attached().await;
    let label = |shell: &WindowShell| shell.tab_row().first().map(|entry| entry.label.clone());
    assert_eq!(
        label(&fixture.window.shell).unwrap().program,
        None,
        "the default setting names the session alone"
    );
    let mut settings = fixture.client.system_settings();
    fixture
        .window
        .during(
            settings.set_terminal_tab_title_mode(pb::SetTerminalTabTitleModeRequest {
                terminal_tab_title_mode: pb::TerminalTabTitleMode::NameAndTerminal.into(),
            }),
        )
        .await
        .unwrap();
    let titled = TabLabel {
        primary: "quake".to_owned(),
        program: Some("notes.md".to_owned()),
    };
    fixture
        .window
        .until("titled the tab after its program", |shell| {
            label(shell).as_ref() == Some(&titled)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picker_opens_project_sessions_without_saving_profile_tabs() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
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

#[tokio::test(flavor = "multi_thread")]
async fn startup_projects_open_in_order_attaching_or_starting_and_the_log_names_skipped_ones() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    fixture.add_project("DLT", "delta", "delta").await;
    // The server keeps names apart by ASCII case only, so these two share a name.
    fixture.add_project("NDA", "Ñandu", "nandu-a").await;
    fixture.add_project("NDB", "ñandu", "nandu-b").await;
    fixture.pause_project("GAM").await;
    // By name, by ID in another case, paused, a name two projects share, and no project.
    fixture.configure_window(
        "[quake]\nstartup_projects = [\"Delta\", \"alp\", \"gam\", \"ÑANDU\", \"gone\"]\n",
    );
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until(
            "opened the startup projects before the restored session, on the one shown last",
            |shell| {
                quake_keys(shell) == ["quake:delta", "quake:alpha", "quake:quake"]
                    && selected(shell) == tab(shell, "quake")
                    && shows(shell, "delta", "ATTACHED delta")
                    && shows(shell, "alpha", "ATTACHED alpha")
            },
        )
        .await;
    let delta = fixture.project_directory("delta");
    assert_eq!(
        started_in(&fixture, "delta").map(std::path::PathBuf::from),
        Some(delta),
        "delta started in its folder: {}",
        fixture.tmux_calls()
    );
    for running_or_skipped in ["alpha", "gamma", "nandu-a", "nandu-b", "gone"] {
        assert_eq!(
            started_in(&fixture, running_or_skipped),
            None,
            "{}",
            fixture.tmux_calls()
        );
    }
    let log = fixture.quake_log();
    for (entry, why) in [
        (
            "entry=gam project=GAM",
            "skipping a startup project, which is paused",
        ),
        (
            "entry=ÑANDU projects=\"NDA, NDB\"",
            "skipping a startup project whose name several projects share",
        ),
        (
            "entry=gone",
            "skipping a startup project, which no project's ID or name matches",
        ),
    ] {
        assert!(
            log.lines()
                .any(|line| line.contains(entry) && line.contains(why)),
            "the log names {entry}: {log}"
        );
    }

    // A startup project's closed tab opens again at the next launch, which starts nothing.
    let id = tab(&fixture.window.shell, "delta").unwrap();
    fixture.window.shell.close_by_user(id);
    fixture
        .window
        .until("closed delta", |shell| {
            quake_keys(shell) == ["quake:alpha", "quake:quake"]
        })
        .await;
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("opened delta again", |shell| {
            quake_keys(shell) == ["quake:delta", "quake:alpha", "quake:quake"]
                && shows(shell, "delta", "ATTACHED delta")
        })
        .await;
    assert_eq!(
        fixture.tmux_calls().matches("new-session").count(),
        2,
        "{}",
        fixture.tmux_calls()
    );
    assert_eq!(work_saved(&mut fixture).await, ["beta", "alpha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quake_starts_a_scratch_session_when_no_startup_project_opens() {
    let mut fixture =
        Fixture::start_quake_configured("[quake]\nstartup_projects = \"beta\"\n").await;
    fixture
        .window
        .until(
            "named the invalid setting and started a scratch session",
            |shell| {
                shell.status().message.contains("`quake.startup_projects`")
                    && quake_keys(shell) == ["quake:quake"]
                    && shows(shell, "quake", "ATTACHED quake")
            },
        )
        .await;

    fixture.configure_window("[quake]\nstartup_projects = [\"gone\"]\n");
    let id = tab(&fixture.window.shell, "quake").unwrap();
    fixture.window.shell.close_by_user(id);
    fixture
        .window
        .until("closed the scratch session", |shell| {
            quake_keys(shell).is_empty()
        })
        .await;
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("started another scratch session", |shell| {
            quake_keys(shell) == ["quake:quake-1"] && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    assert_eq!(fixture.window.shell.status().message, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_tab_starts_beside_a_scratch_tab_or_in_a_project_tab_s_project() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started and showed another scratch session", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && selected(shell) == tab(shell, "quake-1")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    activate_row(&mut fixture.window.shell, &mut list, "New shell in alpha");
    fixture
        .window
        .until(
            "started a shell in alpha beside its running session",
            |shell| {
                quake_keys(shell) == ["quake:quake", "quake:quake-1", "quake:alpha-1"]
                    && selected(shell) == tab(shell, "alpha-1")
                    && shows(shell, "alpha-1", "ATTACHED alpha-1")
            },
        )
        .await;
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started the next shell in alpha", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:quake-1",
                    "quake:alpha-1",
                    "quake:alpha-2",
                ]
                && selected(shell) == tab(shell, "alpha-2")
                && shows(shell, "alpha-2", "ATTACHED alpha-2")
        })
        .await;
    let alpha = fixture.project_directory("alpha");
    for shell in ["alpha-1", "alpha-2"] {
        assert_eq!(
            started_in(&fixture, shell)
                .map(std::path::PathBuf::from)
                .as_ref(),
            Some(&alpha),
            "{}",
            fixture.tmux_calls()
        );
    }
    assert_eq!(
        list.view(&QuakeContext::from_shell(&fixture.window.shell)),
        None,
        "a new tab leaves the list closed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_tab_starts_right_after_the_shown_tab_and_a_shell_row_after_its_machine_s_last() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    activate_row(&mut fixture.window.shell, &mut list, "New shell in alpha");
    fixture
        .window
        .until("started alpha-1 after quake", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:alpha-1"]
                && shows(shell, "alpha-1", "ATTACHED alpha-1")
        })
        .await;

    // A new tab on quake, which alpha-1 follows, goes right after quake.
    let id = tab(&fixture.window.shell, "quake").unwrap();
    fixture.window.shell.select(id);
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started quake-1 right after quake", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1", "quake:alpha-1"]
                && selected(shell) == tab(shell, "quake-1")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    // A shell row's session goes after its machine's last, whichever tab shows.
    activate_row(&mut fixture.window.shell, &mut list, "New shell in alpha");
    fixture
        .window
        .until("started alpha-2 after the last tab", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:quake-1",
                    "quake:alpha-1",
                    "quake:alpha-2",
                ]
                && shows(shell, "alpha-2", "ATTACHED alpha-2")
        })
        .await;

    let id = tab(&fixture.window.shell, "alpha-1").unwrap();
    fixture.window.shell.select(id);
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started alpha-3 right after alpha-1", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:quake-1",
                    "quake:alpha-1",
                    "quake:alpha-3",
                    "quake:alpha-2",
                ]
                && selected(shell) == tab(shell, "alpha-3")
                && shows(shell, "alpha-3", "ATTACHED alpha-3")
        })
        .await;
}

/// Runs `notebook`, initially running `beta`, as [`remote_host`] describes.
fn notebook(directory: &Path) {
    remote_host(directory, &["beta"]);
}

fn on_notebook(name: &str) -> HostSession {
    HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        SessionName::try_new(name.to_owned()).unwrap(),
    )
}

/// Whether the stub's `remote-flags` holds `flag` for the client on `/dev/pts/77`.
fn notebook_flagged(fixture: &Fixture, flag: &str) -> bool {
    std::fs::read_to_string(fixture.executables.path().join("remote-flags")).is_ok_and(|flags| {
        flags.contains(&format!(
            "'tmux' 'refresh-client' '-t' '/dev/pts/77' '-f' '{flag}'\n"
        ))
    })
}

/// Whether the row's host marker names `host`.
fn on_host(row: &QuakeRow, host: &str) -> bool {
    matches!(&row.machine, Some(Machine::Remote { host: named, .. }) if named.as_ref() == host)
}

fn notebook_answered(shell: &WindowShell) -> bool {
    shell.catalog().is_some_and(|catalog| {
        catalog
            .remote_hosts
            .iter()
            .any(|state| matches!(state.listing, RemoteHostListing::Running(_)))
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn project_shells_lead_the_list_and_start_on_the_host_it_chooses() {
    let mut fixture =
        Fixture::start_quake_with(notebook, "[remote]\nhosts = [\"notebook\"]\n").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    toggle_list(&mut fixture.window.shell, &mut list);
    fixture
        .window
        .until("heard from notebook", notebook_answered)
        .await;
    let shell_row = |shell: &WindowShell, list: &QuakeList| {
        list.view(&QuakeContext::from_shell(shell)).unwrap().rows[0].clone()
    };
    let view = list
        .view(&QuakeContext::from_shell(&fixture.window.shell))
        .unwrap();
    let titles: Vec<_> = view.rows.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(
        titles[..3],
        ["New shell in beta", "New shell in alpha", "quake"],
        "Work's projects in order, then the quake's sessions"
    );
    assert_eq!(
        view.selected,
        Some(2),
        "the list opens on the shown session"
    );

    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::Select(0),
    );
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::CycleHost { forward: true },
    );
    assert!(on_host(
        &shell_row(&fixture.window.shell, &list),
        "notebook"
    ));
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::Activate,
    );
    fixture
        .window
        .until("started a shell in beta on notebook", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:notebook:beta-1"]
                && selected(shell) == tab(shell, "beta-1")
                && shows(shell, "beta-1", "REMOTE_ATTACHED")
        })
        .await;
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started the next shell in beta on notebook", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:notebook:beta-1",
                    "quake:notebook:beta-2",
                ]
                && selected(shell) == tab(shell, "beta-2")
                && shows(shell, "beta-2", "REMOTE_ATTACHED")
        })
        .await;
    assert_eq!(
        notebook_calls(&fixture),
        [
            "'mimux' 'project' 'sessions' 'BET' 'beta-1'",
            "'mimux' 'project' 'sessions' 'BET' 'beta-2'",
        ]
    );
    assert_eq!(
        started_in(&fixture, "beta-1"),
        None,
        "{}",
        fixture.tmux_calls()
    );

    toggle_list(&mut fixture.window.shell, &mut list);
    assert!(
        on_host(&shell_row(&fixture.window.shell, &list), "notebook"),
        "beta keeps its host while the quake runs"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_quake_keeps_its_remote_tabs_attached_without_viewing_them() {
    let mut fixture =
        Fixture::start_quake_with(notebook, "[remote]\nhosts = [\"notebook\"]\n").await;
    fixture.quake_attached().await;
    fixture.window.shell.open_session(on_notebook("beta"));
    fixture
        .window
        .until("showed beta on notebook", |shell| {
            selected(shell).is_some_and(|id| Some(id) == tab(shell, "beta"))
                && shows(shell, "beta", "REMOTE_ATTACHED")
        })
        .await;
    let beta = tab(&fixture.window.shell, "beta").unwrap();
    let mark = |shell: &WindowShell| {
        shell
            .tab_row()
            .into_iter()
            .find(|entry| entry.id == beta)
            .and_then(|entry| entry.mark)
    };

    fixture.window.shell.set_window_visible(false);
    let executables = fixture.executables.path().to_owned();
    fixture
        .window
        .until("flagged beta's client on notebook", |_| {
            std::fs::read_to_string(executables.join("remote-flags"))
                .is_ok_and(|flags| flags.ends_with("'-f' 'ignore-size'\n"))
        })
        .await;
    assert!(notebook_flagged(&fixture, "ignore-size"));
    type_into(&fixture.window.shell, "beta", "bell\n");
    fixture
        .window
        .until("marked the hidden beta tab for its bell", |shell| {
            mark(shell) == Some(SessionMark::Attention)
        })
        .await;
    let attachment = fixture
        .window
        .shell
        .terminal(beta)
        .unwrap()
        .attachment()
        .borrow()
        .clone();
    assert!(
        matches!(attachment, AttachmentState::Attached),
        "{attachment:?}"
    );

    fixture.window.shell.set_window_visible(true);
    fixture
        .window
        .until("viewed beta again", |shell| mark(shell).is_none())
        .await;
    fixture
        .window
        .until("let beta's client size its window again", |_| {
            std::fs::read_to_string(executables.join("remote-flags"))
                .is_ok_and(|flags| flags.ends_with("'-f' '!ignore-size'\n"))
        })
        .await;
}

/// Opens the list, selects this machine's session row `session`, moves its host marker forward
/// to notebook, and returns what Enter then does before running it.
async fn move_to_notebook(
    fixture: &mut Fixture,
    list: &mut QuakeList,
    session: &str,
) -> &'static str {
    toggle_list(&mut fixture.window.shell, list);
    fixture
        .window
        .until("heard from notebook", notebook_answered)
        .await;
    let view = list
        .view(&QuakeContext::from_shell(&fixture.window.shell))
        .unwrap();
    let index = view
        .rows
        .iter()
        .position(|row| {
            row.title == session && row.section == QuakeSection::Sessions(Machine::Local)
        })
        .unwrap();
    list_command(
        &mut fixture.window.shell,
        list,
        QuakeListCommand::Select(index),
    );
    list_command(
        &mut fixture.window.shell,
        list,
        QuakeListCommand::CycleHost { forward: true },
    );
    let view = list
        .view(&QuakeContext::from_shell(&fixture.window.shell))
        .unwrap();
    let row = view.selected_row().unwrap();
    assert!(on_host(row, "notebook"), "{row:?}");
    assert!(
        view.footer.iter().any(|hint| hint.keys == "← →"),
        "{:?}",
        view.footer
    );
    let verb = row.verb;
    list_command(&mut fixture.window.shell, list, QuakeListCommand::Activate);
    verb
}

fn notebook_calls(fixture: &Fixture) -> Vec<String> {
    lines(&fixture.executables.path().join("remote-calls"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_session_rows_host_pick_opens_its_project_on_that_host_in_a_new_tab() {
    let mut fixture =
        Fixture::start_quake_with(notebook, "[remote]\nhosts = [\"notebook\"]\n").await;
    fixture.window.shell.open_session(local("beta"));
    let beta = Some(SummonTab {
        session: local("beta"),
        project: Some(project("BET")),
    });
    fixture
        .window
        .until(
            "attached beta here and told the Ask window of its project",
            |shell| shows(shell, "beta", "ATTACHED beta") && summoned_tab(shell) == beta,
        )
        .await;
    let mut list = QuakeList::default();

    let verb = move_to_notebook(&mut fixture, &mut list, "beta").await;
    assert_eq!(verb, "Open");
    fixture
        .window
        .until("attached beta on notebook in a new tab", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:beta", "quake:notebook:beta"]
                && selected(shell).is_some_and(|id| {
                    shell
                        .tabs()
                        .session(id)
                        .is_some_and(|tab| *tab.session() == on_notebook("beta"))
                })
                && shell.tab_row().iter().any(|entry| {
                    entry.host.is_some() && entry.label.primary == "beta" && !entry.stopped
                })
        })
        .await;
    assert!(
        notebook_calls(&fixture).is_empty(),
        "notebook runs beta, so nothing starts there"
    );

    let shown = selected(&fixture.window.shell);
    fixture
        .window
        .shell
        .select(tab_of(&fixture.window.shell, &local("beta")));
    let verb = move_to_notebook(&mut fixture, &mut list, "beta").await;
    assert_eq!(verb, "Switch");
    fixture
        .window
        .until("switched to beta's notebook tab", |shell| {
            selected(shell) == shown
        })
        .await;
    assert_eq!(
        quake_keys(&fixture.window.shell),
        ["quake:quake", "quake:beta", "quake:notebook:beta"]
    );

    fixture.window.shell.open_session(local("alpha"));
    fixture
        .window
        .until("attached alpha here", |shell| {
            shows(shell, "alpha", "ATTACHED alpha")
        })
        .await;
    let verb = move_to_notebook(&mut fixture, &mut list, "alpha").await;
    assert_eq!(verb, "Open");
    fixture
        .window
        .until("started alpha on notebook in a new tab", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:beta",
                    "quake:alpha",
                    "quake:notebook:beta",
                    "quake:notebook:alpha",
                ]
                && selected(shell) == Some(tab_of(shell, &on_notebook("alpha")))
        })
        .await;
    assert_eq!(
        notebook_calls(&fixture),
        ["'mimux' 'project' 'sessions' 'ALP' 'alpha'"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scratch_rows_host_pick_starts_a_scratch_session_on_that_host() {
    let mut fixture =
        Fixture::start_quake_with(notebook, "[remote]\nhosts = [\"notebook\"]\n").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    let verb = move_to_notebook(&mut fixture, &mut list, "quake").await;
    assert_eq!(verb, "Start");
    fixture
        .window
        .until(
            "started a scratch session on notebook in a new tab",
            |shell| {
                quake_keys(shell) == ["quake:quake", "quake:notebook:quake"]
                    && selected(shell) == Some(tab_of(shell, &on_notebook("quake")))
                    && shell
                        .terminal(tab_of(shell, &on_notebook("quake")))
                        .is_some_and(|terminal| {
                            support::screen(terminal).contains("REMOTE_ATTACHED")
                        })
            },
        )
        .await;
    assert_eq!(
        notebook_calls(&fixture),
        ["'mimux' 'terminal' 'scratch' 'quake'"]
    );
}

/// The tab of `session`, whichever machine runs it.
fn tab_of(
    shell: &WindowShell,
    session: &HostSession,
) -> mimux_gui::window_shell::tabs::NativeTabId {
    shell
        .tabs()
        .sessions()
        .iter()
        .find(|tab| tab.session() == session)
        .unwrap()
        .id()
}
