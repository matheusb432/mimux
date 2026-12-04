//! Remote hosts: project shells on the host the list chooses, hidden remote tabs that stay
//! attached, and host picks that open sessions on another machine.

use super::*;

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

/// Whether the stub's `remote-flags` holds the visibility change `flag`.
fn notebook_flagged(fixture: &Fixture, flag: &str) -> bool {
    std::fs::read_to_string(fixture.executables.path().join("remote-flags"))
        .is_ok_and(|flags| flags.lines().any(|line| line == flag))
}

/// Whether the row's host marker names `host`.
fn on_host(row: &QuakeRow, host: &str) -> bool {
    matches!(&row.machine, Some(Machine::Remote { host: named, .. }) if named.as_ref() == host)
}

/// `notebook`'s Wake-on-LAN target, whose home network [`NOTEBOOK_HOME_NETWORK`] is.
const NOTEBOOK_WAKE_CONFIG: &str = "[remote]\nhosts = [\"notebook\"]\nwake = { notebook = { mac = \
     \"02:00:00:00:00:aa\", home_gateway_mac = \"02:00:00:00:00:01\" } }\n";
/// The server's network as `notebook`'s home network, behind its home router.
const NOTEBOOK_HOME_NETWORK: &str = "lo 127.0.0.1 127.255.255.255 02:00:00:00:00:01\n";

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
            quake_keys(shell) == ["quake", "notebook:beta-1"]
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
            quake_keys(shell) == ["quake", "notebook:beta-1", "notebook:beta-2"]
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
        .until("told notebook that beta hid", |_| {
            std::fs::read_to_string(executables.join("remote-flags"))
                .is_ok_and(|flags| flags.ends_with("hidden\n"))
        })
        .await;
    assert!(notebook_flagged(&fixture, "hidden"));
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
        .until("told notebook that beta shows again", |_| {
            std::fs::read_to_string(executables.join("remote-flags"))
                .is_ok_and(|flags| flags.ends_with("shown\n"))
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
            quake_keys(shell) == ["quake", "beta", "notebook:beta"]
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
        ["quake", "beta", "notebook:beta"]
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
            quake_keys(shell) == ["quake", "beta", "alpha", "notebook:beta", "notebook:alpha"]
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
                quake_keys(shell) == ["quake", "notebook:quake"]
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

#[tokio::test(flavor = "multi_thread")]
async fn the_quake_wakes_a_host_that_does_not_answer_and_follows_it_until_it_answers() {
    let mut fixture = Fixture::start_quake_with(
        |directory| {
            notebook(directory);
            std::fs::write(directory.join(LOCAL_NETWORKS_FILE), NOTEBOOK_HOME_NETWORK).unwrap();
            std::fs::write(directory.join("remote-offline"), "").unwrap();
        },
        NOTEBOOK_WAKE_CONFIG,
    )
    .await;
    fixture.quake_attached().await;
    let host = RemoteHost::try_new("notebook".to_owned()).unwrap();
    fixture
        .window
        .until("offered to wake notebook", |shell| {
            matches!(
                shell.host_wake_offer(&host),
                Some(HostWakeOffer::Wake { .. })
            )
        })
        .await;

    fixture.window.shell.wake_host(host.clone());
    fixture
        .window
        .until("said it waits for notebook to wake", |shell| {
            matches!(
                shell.host_wake_offer(&host),
                Some(HostWakeOffer::Waking(status)) if status.starts_with("Waking notebook… usually")
            )
        })
        .await;
    std::fs::remove_file(fixture.executables.path().join("remote-offline")).unwrap();
    fixture
        .window
        .until("heard from notebook after its wake", |shell| {
            notebook_answered(shell) && shell.host_wake_offer(&host).is_none()
        })
        .await;
}
