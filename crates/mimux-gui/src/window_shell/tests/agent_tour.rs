use mimux_models::{
    RemoteHostConnection,
    agents::{
        AgentActivity, AgentPending, AgentStatus, AgentText, AgentTurnEnding, AgentTurnQuestion,
        AgentTurnQuestions, AgentsSnapshot, RemoteHostAgents, RemoteHostAgentsObservation,
    },
};

use super::*;
use crate::{
    test_fixtures::{host, remote},
    window_shell::agents::tour::AgentTourCommand,
};

fn waiting(name: &str, since: i64) -> AgentStatus {
    AgentStatus {
        activity: AgentActivity::Waiting(AgentPending::Input(
            AgentText::from_text("Which branch?").unwrap(),
        )),
        activity_changed_at: AgentTime::from_unix_micros(since),
        ..agent_status(name)
    }
}

fn observe(window: &mut Window, agents: Vec<AgentStatus>) {
    window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(agents).unwrap(),
        remote_hosts: Vec::new(),
    }));
}

#[test]
fn external_and_sidebar_visits_keep_the_original_tab_after_reordering_and_answers() {
    let mut window = window_with_tabs(&["work", "atlas", "quill"]);
    let work = window.session("work");
    window.shell.open_session_when_connected(local("atlas"));
    window.shell.handle(ShellCommand::Status(DesktopStatus {
        connected: true,
        ..DesktopStatus::default()
    }));
    assert_eq!(window.row(), ["work", "*atlas", "quill"]);
    observe(&mut window, vec![waiting("atlas", 1), waiting("quill", 2)]);
    assert_eq!(window.shell.agent_tour().unwrap().origin, "work");

    window.shell.open_agent_session(local("quill"));
    window.update(&[], &[], &["quill", "atlas", "work"]);
    observe(&mut window, Vec::new());
    assert_eq!(window.row(), ["*quill", "atlas", "work"]);
    let tour = window.shell.agent_tour().unwrap();
    assert_eq!(tour.origin, "work");
    assert!(tour.next.is_none());
    window.shell.agent_tour_command(AgentTourCommand::Back);
    assert_eq!(window.shell.tabs().selected_in_row(), Some(work));
    assert!(window.shell.agent_tour().is_none());
}

#[test]
fn next_wraps_in_inbox_order_counting_companions_once_and_hosts_separately() {
    let mut window = window_with_tabs(&["work", "atlas", "quill"]);
    let mut other = session_tab("atlas", None);
    other.session = remote("ridge", "atlas");
    other.key = "1:ridge:atlas".to_owned();
    window.render(|reply| {
        RenderRequest::UpdateTabs(
            NativeTabUpdate {
                close: Vec::new(),
                order: vec![other.key.clone()],
                create: vec![other],
            },
            reply,
        )
    });
    window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(vec![
            waiting("scratch-atlas", 1),
            waiting("quill", 4),
            waiting("atlas", 3),
        ])
        .unwrap(),
        remote_hosts: vec![RemoteHostAgents {
            connection: RemoteHostConnection::default(),
            host: host("ridge"),
            observation: RemoteHostAgentsObservation::Observed(
                AgentStatuses::try_new(vec![waiting("atlas", 2)]).unwrap(),
            ),
        }],
    }));
    window.shell.open_agent_session(local("scratch-atlas"));
    for (position, next) in [
        (1, remote("ridge", "atlas")),
        (2, local("quill")),
        (3, local("atlas")),
    ] {
        let tour = window.shell.agent_tour().unwrap();
        assert_eq!(tour.position, Some(position));
        assert_eq!(tour.count, 3);
        window.shell.agent_tour_command(AgentTourCommand::Next);
        let shown = window.shell.tabs().selected_in_row().unwrap();
        assert_eq!(window.shell.tabs().session(shown).unwrap().session(), &next);
    }
    observe(&mut window, vec![waiting("quill", 4)]);
    assert_eq!(window.shell.agent_tour().unwrap().position, None);
    window.shell.agent_tour_command(AgentTourCommand::Next);
    assert_eq!(
        window.shell.tabs().selected_in_row(),
        Some(window.session("quill"))
    );
    assert!(window.shell.agent_tour().unwrap().next.is_none());
}

#[test]
fn the_tour_visits_completed_questions_after_waits_without_repeating_a_tab() {
    let mut window = window_with_tabs(&["work", "atlas", "quill"]);
    let review = |name| AgentStatus {
        activity: AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        turn_questions: AgentTurnQuestions::from_detected(vec![AgentTurnQuestion::Open(
            AgentText::from_text("Which release?").unwrap(),
        )]),
        ..agent_status(name)
    };
    observe(
        &mut window,
        vec![
            review("quill"),
            review("scratch-atlas"),
            waiting("atlas", 1),
        ],
    );
    window.shell.open_agent_session(local("atlas"));
    let tour = window.shell.agent_tour().unwrap();
    assert_eq!((tour.position, tour.count), (Some(1), 2));
    window.shell.agent_tour_command(AgentTourCommand::Next);
    let tour = window.shell.agent_tour().unwrap();
    assert_eq!(tour.position, Some(2));
    assert_eq!(tour.next, Some(local("atlas")));
    window.shell.agent_tour_command(AgentTourCommand::Back);
    assert_eq!(window.row(), ["*work", "atlas", "quill"]);
}

#[test]
fn opening_a_missing_tab_waits_for_desktop_focus_even_if_the_wait_ends() {
    let mut window = window_with_tabs(&["work"]);
    observe(&mut window, vec![waiting("atlas", 1)]);
    window.shell.open_agent_session(local("atlas"));
    observe(&mut window, Vec::new());
    window.update(&[], &["atlas"], &["work", "atlas"]);
    assert!(window.shell.agent_tour().is_none());
    let atlas = window.session("atlas");
    window.render(|reply| RenderRequest::FocusTab(atlas.get(), reply));
    assert_eq!(window.shell.agent_tour().unwrap().origin, "work");
    window.shell.close_by_user(window.session("work"));
    assert!(window.shell.agent_tour().is_none());
    window.shell.agent_tour_command(AgentTourCommand::Back);
    assert_eq!(window.row(), ["*atlas"]);
}

#[test]
fn ordinary_switches_end_the_tour_and_working_agents_do_not_start_one() {
    let mut window = window_with_tabs(&["work", "atlas", "quill"]);
    observe(
        &mut window,
        vec![waiting("atlas", 1), agent_status("quill")],
    );
    window.shell.open_agent_session(local("quill"));
    assert!(window.shell.agent_tour().is_none());
    window.shell.open_agent_session(local("atlas"));
    assert_eq!(window.shell.agent_tour().unwrap().origin, "quill");
    window.shell.select(window.session("work"));
    window.shell.select(window.session("atlas"));
    assert!(window.shell.agent_tour().is_none());
}
