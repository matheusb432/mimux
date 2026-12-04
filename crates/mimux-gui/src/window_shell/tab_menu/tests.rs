use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{
    ProjectAppearance, ProjectName, RemoteHostConnection, RemoteHostSessions,
    agents::{AgentConversationId, AgentThreadKey},
    terminal_catalog::TerminalCatalogSession,
};

use super::*;
use crate::{
    test_fixtures::{host, local, project_id, remote, session_name},
    window_shell::row::{HostBadge, TabLabel},
};

fn alpha() -> NativeTabProject {
    NativeTabProject {
        id: project_id("ALP"),
        name: ProjectName::try_new("Alpha".to_owned()).unwrap(),
        appearance: ProjectAppearance::default(),
    }
}

fn entry(session: &HostSession, offline: bool) -> TabRowEntry {
    TabRowEntry {
        id: NativeTabId::for_tests(7),
        key: TabRowKey::Session(session.clone()),
        label: TabLabel {
            primary: session.name().to_string(),
            program: Some("claude".to_owned()),
        },
        host: session.host().map(|host| HostBadge {
            host: host.clone(),
            offline,
        }),
        project: Some(alpha()),
        mark: None,
        selected: true,
        stopped: false,
        scratch: false,
    }
}

/// Alpha's catalog row for `session`.
fn row(session: HostSession, live: bool, host_offer: bool) -> TerminalCatalogSession {
    let project = alpha();
    TerminalCatalogSession {
        project: project.id,
        project_name: project.name,
        session,
        appearance: project.appearance,
        live,
        in_profile: true,
        host_offer,
    }
}

/// Alpha runs as `alpha` on this machine, which offers `alpha-1`; `notebook` runs `alpha` and
/// offers `alpha-2`.
fn catalog(notebook: RemoteHostListing) -> TerminalCatalog {
    TerminalCatalog {
        profiles: Vec::new(),
        sessions: vec![
            row(local("alpha"), true, false),
            row(local("alpha-1"), false, false),
            row(remote("notebook", "alpha"), true, false),
            row(remote("notebook", "alpha-2"), false, true),
        ],
        remote_hosts: vec![RemoteHostSessions {
            host: host("notebook"),
            listing: notebook,
            connection: RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }],
    }
}

fn running_notebook() -> RemoteHostListing {
    RemoteHostListing::Running(vec![session_name("alpha")])
}

fn agent(conversation: &str) -> TabMenuAgent {
    TabMenuAgent {
        key: AgentKey {
            host: None,
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
            },
        },
        title: format!("Fix {conversation}"),
        harness: AgentHarness::ClaudeCode,
    }
}

/// The context of `entry`'s menu in the session window, with nothing open but `entry`'s tab.
fn context<'a>(
    entry: &'a TabRowEntry,
    catalog: &'a TerminalCatalog,
    open_sessions: &'a [&'a HostSession],
) -> TabMenuContext<'a> {
    TabMenuContext {
        entry,
        window: WindowCapabilities::MAIN,
        card: None,
        catalog: Some(catalog),
        open_sessions,
        agents: &[],
        pinned: false,
        kill: KillStep::Offered,
    }
}

/// Each item as its label, its detail, and whether it acts.
fn items(view: &TabMenuView) -> Vec<(&str, Option<&str>, bool)> {
    view.items
        .iter()
        .map(|item| {
            (
                item.label.as_str(),
                item.detail.as_deref(),
                item.action.is_some(),
            )
        })
        .collect()
}

fn action<'a>(view: &'a TabMenuView, label: &str) -> &'a TabMenuAction {
    view.items
        .iter()
        .find(|item| item.label == label)
        .and_then(|item| item.action.as_ref())
        .unwrap()
}

#[test]
fn a_live_project_tab_offers_a_new_session_close_and_kill() {
    let session = local("alpha");
    let entry = entry(&session, false);
    let catalog = catalog(running_notebook());
    let view = tab_menu(&context(&entry, &catalog, &[&session]));

    assert_eq!(
        (view.title.as_str(), view.program.as_deref()),
        ("alpha", Some("claude"))
    );
    assert_eq!(
        items(&view),
        [
            ("New session in Alpha", Some("alpha-1"), true),
            ("Edit project…", None, true),
            ("Close tab", None, true),
            ("Kill session", None, true),
        ]
    );
    assert_eq!(
        action(&view, "New session in Alpha"),
        &TabMenuAction::Run(TabMenuCommand::NewSession(local("alpha-1")))
    );
    assert_eq!(action(&view, "Kill session"), &TabMenuAction::AskKill);
    assert_eq!(view.agents, []);
}

#[test]
fn kill_asks_to_confirm_before_it_kills() {
    let session = local("alpha");
    let entry = entry(&session, false);
    let catalog = catalog(running_notebook());
    let view = tab_menu(&TabMenuContext {
        kill: KillStep::Confirming,
        ..context(&entry, &catalog, &[&session])
    });

    assert_eq!(
        action(&view, "Kill alpha?"),
        &TabMenuAction::Run(TabMenuCommand::Kill(session))
    );
    assert!(!view.items.iter().any(|item| item.label == "Kill session"));
}

#[test]
fn a_stopped_tab_reopens_and_a_disconnected_one_retries_without_kill_once_its_session_ended() {
    let session = local("alpha-1");
    let entry = entry(&session, false);
    let mut catalog = catalog(running_notebook());
    // The catalog offers the lowest index neither running nor saved as a tab.
    catalog
        .sessions
        .insert(2, row(local("alpha-2"), false, false));
    let open = [&session];
    let view = tab_menu(&TabMenuContext {
        card: Some(StatusCardAction::Reopen),
        ..context(&entry, &catalog, &open)
    });
    assert_eq!(
        items(&view),
        [
            ("Reopen", None, true),
            ("New session in Alpha", Some("alpha-2"), true),
            ("Edit project…", None, true),
            ("Close tab", None, true),
        ]
    );

    let view = tab_menu(&TabMenuContext {
        card: Some(StatusCardAction::Retry),
        ..context(&entry, &catalog, &open)
    });
    assert_eq!(
        action(&view, "Retry now"),
        &TabMenuAction::Run(TabMenuCommand::Retry)
    );
}

#[test]
fn a_tab_on_an_offline_host_names_why_it_cannot_kill_or_start() {
    let session = remote("notebook", "alpha");
    let entry = entry(&session, true);
    let catalog = catalog(RemoteHostListing::Unreachable {
        cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
        reason: "ssh failed".to_owned(),
        last_known_sessions: vec![session_name("alpha")],
    });
    let view = tab_menu(&context(&entry, &catalog, &[&session]));

    assert_eq!(
        items(&view),
        [
            ("New session in Alpha", Some("notebook is offline"), false),
            ("Edit project…", None, true),
            ("Close tab", None, true),
            ("Kill session", Some("notebook is offline"), false),
        ]
    );
}

#[test]
fn a_new_session_starts_on_the_tabs_host_once_it_answered() {
    let session = remote("notebook", "alpha");
    let entry = entry(&session, false);
    let catalog_running = catalog(running_notebook());
    let view = tab_menu(&context(&entry, &catalog_running, &[&session]));
    assert_eq!(
        action(&view, "New session in Alpha"),
        &TabMenuAction::Run(TabMenuCommand::NewSession(remote("notebook", "alpha-2")))
    );

    let mut catalog_pending = catalog(RemoteHostListing::Pending);
    catalog_pending.sessions.retain(|entry| !entry.host_offer);
    let view = tab_menu(&context(&entry, &catalog_pending, &[&session]));
    assert_eq!(
        items(&view)[0],
        ("New session in Alpha", Some("Waiting for notebook"), false)
    );
}

#[test]
fn each_agent_thread_gets_a_section() {
    let session = local("alpha");
    let entry = entry(&session, false);
    let catalog = catalog(running_notebook());
    let agents = [agent("one"), agent("two")];
    let view = tab_menu(&TabMenuContext {
        agents: &agents,
        pinned: true,
        ..context(&entry, &catalog, &[&session])
    });

    let sections: Vec<(&str, Vec<&str>)> = view
        .agents
        .iter()
        .map(|section| {
            (
                section.title.as_str(),
                section
                    .items
                    .iter()
                    .map(|item| item.label.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        sections,
        [
            ("Fix one", vec!["Show in Agents panel", "Unpin"]),
            ("Fix two", vec!["Show in Agents panel", "Unpin"]),
        ]
    );
    let first = &view.agents[0];
    assert_eq!(
        first.items[0].action,
        Some(TabMenuAction::Run(TabMenuCommand::ShowAgent(
            agents[0].key.clone()
        )))
    );
    assert_eq!(
        first.items[1].action,
        Some(TabMenuAction::Run(TabMenuCommand::TogglePin(session)))
    );
}

#[test]
fn the_quake_offers_its_projects_card_without_new_sessions_or_agent_items() {
    let scratch = local("quake-1");
    let mut entry = entry(&scratch, false);
    entry.project = None;
    let catalog = catalog(running_notebook());
    let agents = [agent("one")];
    // The catalog lists no scratch session; the quake keeps only sessions that still run.
    let view = tab_menu(&TabMenuContext {
        window: WindowCapabilities::QUAKE,
        card: Some(StatusCardAction::Reopen),
        agents: &agents,
        ..context(&entry, &catalog, &[&scratch])
    });
    assert_eq!(
        items(&view),
        [
            ("Reopen", None, true),
            ("Close tab", None, true),
            ("Kill session", None, true),
        ]
    );
    assert_eq!(view.agents, []);

    let session = local("alpha");
    let mut entry_project = entry.clone();
    entry_project.key = TabRowKey::Session(session.clone());
    entry_project.project = Some(alpha());
    let view = tab_menu(&TabMenuContext {
        window: WindowCapabilities::QUAKE,
        ..context(&entry_project, &catalog, &[&session])
    });
    assert_eq!(
        items(&view),
        [
            ("Edit project…", None, true),
            ("Close tab", None, true),
            ("Kill session", None, true),
        ]
    );
}

#[test]
fn the_settings_tab_offers_close_only() {
    let mut entry = entry(&local("alpha"), false);
    entry.key = TabRowKey::Settings;
    entry.label = TabLabel {
        primary: "Settings".to_owned(),
        program: None,
    };
    entry.project = None;
    let catalog = catalog(running_notebook());
    let view = tab_menu(&TabMenuContext {
        card: Some(StatusCardAction::Reopen),
        ..context(&entry, &catalog, &[])
    });

    assert_eq!(view.title, "Settings");
    assert_eq!(items(&view), [("Close tab", None, true)]);
}

/// What a session window does with each command its tab menus carry, and what it asks its task.
mod run {
    use mimux_application::ghostty::{
        open_desktop_session::OpenDesktopSession, ports::NativeTabCloseReason,
    };
    use mimux_models::agents::{AgentStatuses, AgentsSnapshot};

    use super::*;
    use crate::{
        test_fixtures::{HeadlessWindow, agent_status, session_tab},
        window_shell::{
            ShellCommand, ShellEvent, WindowShell, side_panel::SidePanel, tabs::SessionTab,
        },
    };

    /// A session window showing `alpha` of `ALP`, then `beta`, which has told its task nothing
    /// since.
    fn window() -> HeadlessWindow {
        let mut window = HeadlessWindow::new(WindowCapabilities::MAIN);
        window.restore(vec![
            session_tab("alpha", Some("ALP")),
            session_tab("beta", None),
        ]);
        window.sent();
        window
    }

    fn tab(shell: &WindowShell, session: &str) -> Option<NativeTabId> {
        shell
            .tabs()
            .sessions()
            .iter()
            .find(|tab| *tab.session() == local(session))
            .map(SessionTab::id)
    }

    #[test]
    fn close_closes_the_tab_and_tells_the_task_the_user_closed_it() {
        let mut window = window();
        let alpha = tab(&window.shell, "alpha").unwrap();

        window
            .shell
            .run_tab_menu_command(alpha, TabMenuCommand::Close);

        assert_eq!(tab(&window.shell, "alpha"), None);
        assert_eq!(
            window.sent(),
            [
                ShellEvent::Viewed(Some(local("beta"))),
                ShellEvent::Closed {
                    key: "1:alpha".to_owned(),
                    session: local("alpha"),
                    reason: NativeTabCloseReason::User,
                }
            ]
        );
    }

    #[test]
    fn kill_asks_the_task_to_end_the_session_whose_tab_waits_for_it() {
        let mut window = window();
        let alpha = tab(&window.shell, "alpha").unwrap();

        window
            .shell
            .run_tab_menu_command(alpha, TabMenuCommand::Kill(local("alpha")));

        assert_eq!(window.sent(), [ShellEvent::Kill(local("alpha"))]);
        assert_eq!(tab(&window.shell, "alpha"), Some(alpha));
    }

    #[test]
    fn a_new_session_opens_shown_right_after_the_tab_whose_menu_started_it() {
        let mut window = window();
        let alpha = tab(&window.shell, "alpha").unwrap();

        window
            .shell
            .run_tab_menu_command(alpha, TabMenuCommand::NewSession(local("alpha-1")));

        assert_eq!(
            window.sent(),
            [ShellEvent::Open(OpenDesktopSession {
                session: local("alpha-1"),
                insert_after: Some(local("alpha")),
                show: true,
            })]
        );
    }

    #[test]
    fn an_agents_section_shows_its_row_in_the_agents_panel_and_pins_its_session() {
        let mut window = window();
        window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
            local: AgentStatuses::try_new(vec![agent_status("alpha")]).unwrap(),
            remote_hosts: Vec::new(),
        }));
        let alpha = tab(&window.shell, "alpha").unwrap();
        let view = window.shell.tab_menu(alpha, KillStep::Offered).unwrap();
        let commands: Vec<TabMenuCommand> = view.agents[0]
            .items
            .iter()
            .filter_map(|item| match item.action.clone()? {
                TabMenuAction::Run(command) => Some(command),
                TabMenuAction::AskKill => None,
            })
            .collect();

        for command in commands {
            window.shell.run_tab_menu_command(alpha, command);
        }

        assert!(window.shell.shows_side_panel(SidePanel::Agents));
        assert_eq!(window.shell.pinned_agent_sessions(), [local("alpha")]);
    }

    #[test]
    fn a_tab_that_left_the_row_or_a_closing_window_runs_nothing() {
        let mut window = window();
        let alpha = tab(&window.shell, "alpha").unwrap();
        let beta = tab(&window.shell, "beta").unwrap();
        window.shell.close_by_user(alpha);
        window.sent();

        window
            .shell
            .run_tab_menu_command(alpha, TabMenuCommand::Kill(local("alpha")));
        assert_eq!(window.sent(), []);

        window.shell.teardown();
        window.sent();
        window
            .shell
            .run_tab_menu_command(beta, TabMenuCommand::Kill(local("beta")));
        assert_eq!(window.sent(), []);
    }
}
