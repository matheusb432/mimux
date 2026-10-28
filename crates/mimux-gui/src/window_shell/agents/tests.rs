use mimux_models::{
    SessionName,
    agents::{
        AgentContextUse, AgentConversationId, AgentFailure, AgentQuestion, AgentQuestions,
        AgentStatus, AgentStatuses, AgentStep, AgentTask, AgentTaskSummary, AgentText,
        AgentToolName, RemoteHostAgents,
    },
    terminal_activity::TerminalPaneId,
};

use super::*;

const MINUTE: i64 = 60 * 1_000_000;

fn text(raw: &str) -> AgentText {
    AgentText::from_text(raw).unwrap()
}

fn host(raw: &str) -> RemoteHost {
    RemoteHost::try_new(raw.to_owned()).unwrap()
}

fn at(minutes: i64) -> AgentTime {
    AgentTime::from_unix_micros(minutes * MINUTE)
}

fn agent(name: &str, activity: AgentActivity, changed_minute: i64) -> AgentStatus {
    AgentStatus {
        conversation: AgentConversationId::try_new(format!("conversation-{name}")).unwrap(),
        session: SessionName::try_new(name.to_owned()).unwrap(),
        pane: TerminalPaneId::new(1),
        activity,
        activity_revision: AgentActivityRevision::new(3),
        step: None,
        turn_started_at: None,
        activity_changed_at: at(changed_minute),
        context: None,
        tasks: Vec::new(),
    }
}

fn permission(summary: &str) -> AgentActivity {
    AgentActivity::Waiting(AgentPending::Permission(AgentStep {
        tool: AgentToolName::from_text("Bash").unwrap(),
        summary: AgentText::from_text(summary),
    }))
}

fn question(multi_select: bool) -> AgentActivity {
    AgentActivity::Waiting(AgentPending::Questions(
        AgentQuestions::try_new(vec![
            AgentQuestion::try_new(
                None,
                text("How should pipelines move?"),
                multi_select,
                vec![text("Shim"), text("Rewrite")],
            )
            .unwrap(),
        ])
        .unwrap(),
    ))
}

fn failed() -> AgentActivity {
    AgentActivity::Errored(AgentFailure {
        kind: text("overloaded"),
        message: AgentText::from_text("API Error: 529"),
    })
}

fn panel(local: Vec<AgentStatus>, remote: Vec<RemoteHostAgents>) -> AgentsPanel {
    let mut panel = AgentsPanel::default();
    panel.observe(AgentsSnapshot {
        local: AgentStatuses::try_new(local).unwrap(),
        remote_hosts: remote,
    });
    panel
}

fn sessions(rows: &[AgentRowView]) -> Vec<String> {
    rows.iter().map(|row| row.session.key()).collect()
}

#[test]
fn agents_that_need_the_owner_come_first_then_working_then_done() {
    let mut working_long = agent("atlas", AgentActivity::Working, 50);
    working_long.turn_started_at = Some(at(10));
    let mut working_short = agent("quill", AgentActivity::Working, 55);
    working_short.turn_started_at = Some(at(40));
    let remote = RemoteHostAgents {
        host: host("gus"),
        observation: RemoteHostAgentsObservation::Observed(
            AgentStatuses::try_new(vec![agent("lumen-2", question(false), 30)]).unwrap(),
        ),
    };
    let panel = panel(
        vec![
            agent("lumen", failed(), 20),
            agent("atlas-2", permission("just test -p upload"), 45),
            working_short,
            working_long,
            agent("harbor", AgentActivity::Done, 5),
            agent("harbor-2", AgentActivity::Done, 58),
        ],
        vec![remote],
    );

    let view = panel.view(at(60), "tower");

    assert_eq!(view.needs_owner, 3);
    assert_eq!(panel.needs_owner(), 3);
    assert_eq!(view.total(), 7);
    assert_eq!(view.places, "on tower and gus");
    let cards: Vec<_> = view
        .cards
        .iter()
        .map(|card| card.row.session.key())
        .collect();
    assert_eq!(cards, ["gus:lumen-2", "atlas-2", "lumen"]);
    assert_eq!(sessions(&view.working), ["atlas", "quill"]);
    assert_eq!(sessions(&view.done), ["harbor-2", "harbor"]);
    assert_eq!(view.cards[0].row.key.host, Some(host("gus")));
    assert_eq!(view.working[0].elapsed, "50m");
    assert_eq!(view.cards[1].row.elapsed, "15m");
}

#[test]
fn cards_offer_the_answers_their_terminal_dialog_takes() {
    let panel = panel(
        vec![
            agent("a-permission", permission("just test"), 1),
            agent("b-choice", question(false), 2),
            agent("c-multi", question(true), 3),
            agent(
                "d-input",
                AgentActivity::Waiting(AgentPending::Input(text("Claude needs your input"))),
                4,
            ),
            agent("e-failed", failed(), 5),
        ],
        Vec::new(),
    );
    let view = panel.view(at(10), "tower");
    let answers = |index: usize| -> Vec<(String, AgentAnswer)> {
        view.cards[index]
            .answers
            .iter()
            .map(|choice| (choice.label.clone(), choice.answer))
            .collect()
    };

    assert_eq!(view.cards[0].headline, "Needs permission");
    assert_eq!(view.cards[0].detail, "$ just test");
    assert!(view.cards[0].detail_is_command);
    assert_eq!(
        answers(0),
        [
            ("Allow once".to_owned(), AgentAnswer::AllowOnce),
            ("Deny".to_owned(), AgentAnswer::Deny)
        ]
    );
    assert_eq!(view.cards[1].detail, "How should pipelines move?");
    assert_eq!(
        answers(1),
        [
            ("Shim".to_owned(), AgentAnswer::Option(0)),
            ("Rewrite".to_owned(), AgentAnswer::Option(1))
        ]
    );
    assert!(view.cards[2].open_to_answer && view.cards[2].answers.is_empty());
    assert!(view.cards[3].open_to_answer);
    assert_eq!(view.cards[4].detail, "API Error: 529 (overloaded)");
    assert_eq!(answers(4), [("Retry turn".to_owned(), AgentAnswer::Retry)]);
}

#[test]
fn rows_show_the_step_context_and_first_linked_task() {
    let mut working = agent("atlas", AgentActivity::Working, 1);
    working.step = Some(AgentStep {
        tool: AgentToolName::from_text("Read").unwrap(),
        summary: AgentText::from_text("src/main.rs"),
    });
    working.context = AgentContextUse::try_new(42).ok();
    working.tasks = vec![
        AgentTask {
            id: AgentTaskId::try_new("MUX-0290".to_owned()).unwrap(),
            summary: Some(AgentTaskSummary {
                title: text("agents: report state"),
                status: text("active"),
            }),
        },
        AgentTask {
            id: AgentTaskId::try_new("MUX-0291".to_owned()).unwrap(),
            summary: None,
        },
    ];
    let view = panel(vec![working], Vec::new()).view(at(1), "tower");
    let row = &view.working[0];
    assert_eq!(row.step.as_deref(), Some("Read: src/main.rs"));
    assert_eq!(row.context_percent, Some(42));
    assert_eq!(row.elapsed, "<1m");
    assert_eq!(
        row.task,
        Some(AgentTaskLink {
            id: AgentTaskId::try_new("MUX-0290".to_owned()).unwrap(),
            title: Some("agents: report state".to_owned()),
        })
    );
}

#[test]
fn elapsed_time_reads_in_minutes_hours_and_days() {
    assert_eq!(elapsed_label(AgentElapsed::UnderMinute), "<1m");
    assert_eq!(elapsed_label(AgentElapsed::Minutes(4)), "4m");
    assert_eq!(
        elapsed_label(AgentElapsed::Hours {
            hours: 1,
            minutes: 5
        }),
        "1h 05m"
    );
    assert_eq!(
        elapsed_label(AgentElapsed::Days { days: 2, hours: 3 }),
        "2d 3h"
    );
}

#[test]
fn places_name_this_machine_then_observed_hosts() {
    assert_eq!(places_label(&["tower"]), "on tower");
    assert_eq!(
        places_label(&["tower", "gus", "build"]),
        "on tower, gus, and build"
    );
    let panel = panel(
        Vec::new(),
        vec![
            RemoteHostAgents {
                host: host("gus"),
                observation: RemoteHostAgentsObservation::Unreachable("timed out".to_owned()),
            },
            RemoteHostAgents {
                host: host("build"),
                observation: RemoteHostAgentsObservation::Pending,
            },
        ],
    );
    let view = panel.view(at(0), "tower");
    assert_eq!(view.places, "on tower");
    assert_eq!(view.unreachable, [(host("gus"), "timed out".to_owned())]);
}

#[test]
fn one_answer_at_a_time_and_a_refusal_shows_on_its_card_until_it_expires() {
    let mut panel = panel(vec![agent("atlas", permission("just test"), 1)], Vec::new());
    let key = panel.view(at(1), "tower").cards[0].row.key.clone();
    let revision = AgentActivityRevision::new(3);

    let request = panel
        .answer(&key, revision, AgentAnswer::AllowOnce)
        .unwrap();
    assert_eq!(
        request.kind,
        AgentRequestKind::Answer(AgentAnswerRequest {
            host: None,
            conversation: key.conversation.clone(),
            revision,
            answer: AgentAnswer::AllowOnce,
        })
    );
    assert!(panel.view(at(1), "tower").cards[0].answering);
    assert_eq!(panel.answer(&key, revision, AgentAnswer::Deny), None);

    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("the agent moved on since it was shown".to_owned()),
        },
        at(2),
    );
    let card = &panel.view(at(2), "tower").cards[0];
    assert!(!card.answering);
    assert_eq!(
        card.notice.as_deref(),
        Some("the agent moved on since it was shown")
    );
    assert_eq!(panel.view(at(3), "tower").cards[0].notice, None);

    let retried = panel.answer(&key, revision, AgentAnswer::Deny).unwrap();
    panel.reply(
        AgentReply {
            id: retried.id,
            outcome: AgentOutcome::Done,
        },
        at(3),
    );
    assert!(!panel.view(at(3), "tower").cards[0].answering);
}

#[test]
fn a_failed_open_shows_above_the_cards() {
    let mut panel = AgentsPanel::default();
    let session = HostSession::local(SessionName::try_new("notes".to_owned()).unwrap());
    let request = panel.open(session.clone());
    assert_eq!(request.kind, AgentRequestKind::Open(session));
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("session belongs to no active project".to_owned()),
        },
        at(0),
    );
    assert_eq!(
        panel.view(at(0), "tower").notice.as_deref(),
        Some("session belongs to no active project")
    );
}

#[test]
fn the_task_popover_loads_the_task_it_shows() {
    let mut panel = AgentsPanel::default();
    let id = |raw: &str| AgentTaskId::try_new(raw.to_owned()).unwrap();
    let first = panel.show_task(id("MUX-1"));
    assert_eq!(first.kind, AgentRequestKind::Task(id("MUX-1")));
    let second = panel.show_task(id("MUX-2"));
    let details = AgentTaskDetails {
        title: "Second".to_owned(),
        status: "active".to_owned(),
        body: "## Goals".to_owned(),
        path: PathBuf::from("/tasks/MUX-2.md"),
    };
    panel.reply(
        AgentReply {
            id: first.id,
            outcome: AgentOutcome::Failed("late".to_owned()),
        },
        at(0),
    );
    assert_eq!(
        panel.view(at(0), "tower").task.map(|task| task.state),
        Some(AgentTaskState::Loading)
    );
    panel.reply(
        AgentReply {
            id: second.id,
            outcome: AgentOutcome::Task(details.clone()),
        },
        at(0),
    );
    assert_eq!(
        panel.view(at(0), "tower").task,
        Some(AgentTaskPopover {
            id: id("MUX-2"),
            state: AgentTaskState::Loaded(details),
        })
    );
    panel.close_task();
    assert_eq!(panel.view(at(0), "tower").task, None);
}
