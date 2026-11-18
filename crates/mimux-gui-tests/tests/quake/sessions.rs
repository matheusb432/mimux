//! The quake's own sessions: its scratch session, the list's starts, closes, attaches, and kills,
//! relaunches, detached and failed sessions, reconnects, and its session cap.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_quake_starts_a_scratch_session_and_leaves_profile_tabs_alone() {
    let mut fixture = Fixture::start_quake("").await;
    fixture
        .window
        .until("started and attached its scratch session", |shell| {
            quake_keys(shell) == ["quake"] && shows(shell, "quake", "ATTACHED quake")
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
            quake_keys(shell) == ["quake", "quake-1"]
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
            quake_keys(shell) == ["quake"]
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
            quake_keys(shell) == ["quake", "quake-1"]
                && selected(shell) == tab(shell, "quake-1")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("restored both sessions on the one shown last", |shell| {
            quake_keys(shell) == ["quake", "quake-1"]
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
    assert_eq!(quake_keys(shell), ["quake", "quake-1"]);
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
            quake_keys(shell) == ["quake"] && stopped(shell, "quake")
        })
        .await;

    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("restored the detached session and attached it", |shell| {
            quake_keys(shell) == ["quake"]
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
            quake_keys(shell) == ["quake"]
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
            |shell| quake_keys(shell) == ["quake"] && shows(shell, "quake", "ATTACHED quake"),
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
    assert_eq!(quake_keys(&fixture.window.shell), ["quake"]);

    fixture
        .window
        .shell
        .start_scratch(None, None, ScratchFolder::Home);
    fixture
        .window
        .until("started a session over the new connection", |shell| {
            quake_keys(shell) == ["quake", "quake-1"] && shows(shell, "quake-1", "ATTACHED quake-1")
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
    assert_eq!(quake_keys(&fixture.window.shell), ["quake"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scratch_session_starts_in_the_folder_it_names_after_the_tab_it_came_from() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let folder = tempfile::tempdir().unwrap();
    let directory = mimux_models::ProjectPath::try_new(folder.path().to_path_buf()).unwrap();
    fixture.window.shell.start_scratch(
        None,
        Some(local("quake")),
        ScratchFolder::Chosen(directory),
    );
    fixture
        .window
        .until("started a session beside the quake's", |shell| {
            quake_keys(shell) == ["quake", "quake-1"]
        })
        .await;
    assert_eq!(
        started_in(&fixture, "quake-1").as_deref(),
        folder.path().to_str()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_new_tab_key_starts_a_shell_in_the_shown_panes_folder_or_else_home() {
    let mut fixture = Fixture::start_quake_with(pane_folders, "").await;
    fixture.quake_attached().await;
    let folder = tempfile::tempdir().unwrap();
    let pane_folder = fixture.executables.path().join("pane-folder");
    std::fs::write(&pane_folder, folder.path().as_os_str().as_encoded_bytes()).unwrap();
    let mut list = QuakeList::default();
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started a session beside the quake's", |shell| {
            quake_keys(shell) == ["quake", "quake-1"]
        })
        .await;
    assert_eq!(
        started_in(&fixture, "quake-1").as_deref(),
        folder.path().to_str()
    );

    let gone = folder.path().join("deleted worktree");
    std::fs::write(&pane_folder, gone.as_os_str().as_encoded_bytes()).unwrap();
    fixture
        .window
        .until("showed the new session", |shell| {
            shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started a session in the home folder instead", |shell| {
            quake_keys(shell) == ["quake", "quake-1", "quake-2"]
        })
        .await;
    assert_eq!(
        started_in(&fixture, "quake-2").map(PathBuf::from),
        Some(fixture.server.home())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chosen_folder_that_is_gone_fails_the_new_session() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let folder = tempfile::tempdir().unwrap();
    let gone = mimux_models::ProjectPath::try_new(folder.path().join("gone")).unwrap();
    fixture
        .window
        .shell
        .start_scratch(None, Some(local("quake")), ScratchFolder::Chosen(gone));
    fixture
        .window
        .until("said the folder is gone", |shell| {
            shell.status().message.contains("starting a session in")
        })
        .await;
    assert_eq!(quake_keys(&fixture.window.shell), ["quake"]);
    assert_eq!(started_in(&fixture, "quake-1"), None);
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

    fixture
        .window
        .shell
        .start_scratch(None, None, ScratchFolder::Home);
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
            quake_keys(shell) == ["quake", "notes"] && shows(shell, "notes", "ATTACHED notes")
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
            quake_keys(shell) == ["quake"]
                && !shell.sessions_outside_projects().contains(&local("notes"))
        })
        .await;
    assert!(
        fixture.tmux_calls().contains("kill-session -t =notes"),
        "{}",
        fixture.tmux_calls()
    );
}
