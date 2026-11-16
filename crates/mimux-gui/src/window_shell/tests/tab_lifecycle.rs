//! Closing the window, tabs stopping, and reopening or reattaching them.

use super::*;
use crate::{
    tab_terminal::TabTerminalEnd,
    window_shell::status_card::{EnterOutcome, EnterPress, StatusCardAction},
};

#[test]
fn a_closing_window_tells_the_desktop_it_closes_and_then_nothing() {
    let mut window = window_with_tabs(&["alpha"]);
    let alpha = window.session("alpha");
    let session = local("alpha");
    std::iter::from_fn(|| window.events.try_recv().ok()).for_each(drop);

    window.shell.teardown();
    window.shell.teardown();
    window.shell.open_session(session.clone());
    window.shell.kill_session(session);
    window.shell.summarize_profiles();
    window.shell.request_picker();
    window.shell.close_by_user(alpha);

    let sent: Vec<_> = std::iter::from_fn(|| window.events.try_recv().ok()).collect();
    assert_eq!(sent, [ShellEvent::WindowClosing]);
}

#[test]
fn only_a_session_end_rejection_or_failure_stops_a_tab() {
    let missing = TerminalRejection::SessionNotFound {
        session_name: session_name("alpha"),
    };
    assert_eq!(TabStop::from_end(&TabTerminalEnd::Closed), None);
    assert_eq!(
        TabStop::from_end(&TabTerminalEnd::SessionEnded),
        Some(TabStop::SessionEnded)
    );
    assert_eq!(
        TabStop::from_end(&TabTerminalEnd::Rejected(missing)),
        Some(TabStop::SessionMissing)
    );
    assert_eq!(
        TabStop::from_end(&TabTerminalEnd::Rejected(TerminalRejection::OpenFailed)),
        Some(TabStop::AttachFailed)
    );
}

#[test]
fn an_agents_session_shows_its_attached_tab_and_reattaches_a_stopped_one() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    window.update(&[], &["alpha", "beta"], &["alpha", "beta"]);
    let beta = window.session("beta");
    window.shell.select(beta);
    let agent_requests = |window: &mut Window| -> Vec<agents::AgentRequestKind> {
        std::iter::from_fn(|| window.events.try_recv().ok())
            .filter_map(|event| match event {
                ShellEvent::Agent(request) => Some(request.kind),
                _ => None,
            })
            .collect()
    };
    agent_requests(&mut window);

    window.shell.open_agent_session(local("alpha"));
    assert_eq!(window.row(), ["*alpha", "beta"]);
    assert_eq!(agent_requests(&mut window), []);

    window
        .shell
        .terminal_notice(TerminalNotice::Finished(beta, TabTerminalEnd::SessionEnded));
    assert_eq!(window.row(), ["*alpha", "beta!"]);
    window.shell.open_agent_session(local("beta"));
    assert_eq!(
        agent_requests(&mut window),
        [agents::AgentRequestKind::Open(local("beta"))]
    );
}

#[test]
fn enter_reopens_the_shown_stopped_tab_unless_a_picker_or_the_lost_server_panel_covers_its_card() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    window.update(&[], &["alpha", "beta"], &["alpha", "beta"]);
    let alpha = window.session("alpha");
    window.shell.select(alpha);
    window.shell.terminal_notice(TerminalNotice::Finished(
        alpha,
        TabTerminalEnd::SessionEnded,
    ));
    let press = |shell: &mut WindowShell| {
        let action = shell.press_enter(EnterPress {
            modified: false,
            terminal_focused: true,
        });
        shell.release_enter();
        action
    };
    let reopen = EnterOutcome::Perform(alpha, StatusCardAction::Reopen);
    assert_eq!(press(&mut window.shell), reopen);

    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert_eq!(press(&mut window.shell), EnterOutcome::Pass);
    window.shell.palette_command(PaletteCommand::Dismiss);
    assert_eq!(press(&mut window.shell), reopen);

    assert!(window.shell.open_task_picker());
    assert_eq!(press(&mut window.shell), EnterOutcome::Pass);
    window.shell.close_task_picker();
    assert_eq!(press(&mut window.shell), reopen);

    window.shell.set_server_reach(ServerReach::Lost {
        cause: "invented outage".to_owned(),
        retry_at: Instant::now(),
    });
    assert_eq!(press(&mut window.shell), EnterOutcome::Pass);
    window.shell.set_server_reach(ServerReach::Reached);
    assert_eq!(press(&mut window.shell), reopen);

    // Beta's terminal keeps reattaching without a server, so its card never offers Reopen.
    window.shell.select(window.session("beta"));
    assert!(!matches!(
        press(&mut window.shell),
        EnterOutcome::Perform(_, StatusCardAction::Reopen)
    ));
}
