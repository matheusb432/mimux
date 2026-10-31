use mimux_models::{
    SessionName,
    agents::{
        AgentContextUse, AgentConversationId, AgentFailure, AgentQuestion, AgentQuestions,
        AgentStatus, AgentStatuses, AgentStep, AgentTask, AgentTaskSummary, AgentText,
        AgentToolName, AgentTurnEnding, RemoteHostAgents, RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::usage_display::AccountsShown;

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
        running_tool: None,
        answering: false,
        live_subagents: 0,
        prompt_cache: None,
        context_tokens: None,
        title: None,
        harness: mimux_models::agents::AgentHarness::ClaudeCode,
        claude_home: None,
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
            agent(
                "harbor",
                AgentActivity::Done(Some(AgentTurnEnding::Aborted)),
                5,
            ),
            agent(
                "harbor-2",
                AgentActivity::Done(Some(AgentTurnEnding::Answered)),
                58,
            ),
        ],
        vec![remote],
    );

    let view = panel.view(at(60), &AccountsShown::default());

    assert_eq!(view.needs_owner, 3);
    assert_eq!(panel.needs_owner(), 3);
    assert_eq!(view.total(), 7);
    assert_eq!(
        sessions(&view.rows),
        [
            "gus:lumen-2",
            "atlas-2",
            "lumen",
            "atlas",
            "quill",
            "harbor-2",
            "harbor"
        ]
    );
    let rows = &view.rows;
    assert_eq!(rows[0].key.host, Some(host("gus")));
    assert_eq!(rows[3].elapsed, "50m");
    assert_eq!(rows[1].elapsed, "15m");
    // Only agents that need the owner ask anything of them, which their last line says.
    assert!(rows[..3].iter().all(|row| row.ask.is_some()));
    assert!(rows[3..].iter().all(|row| row.ask.is_none()));
    assert_eq!(rows[1].activity, "$ just test -p upload");
    assert_eq!(rows[3].activity, "Thinking");
    assert_eq!(rows[5].activity, "Finished its turn");
    assert_eq!(rows[6].activity, "Stopped");
    // Done agents say how their turn ended.
    assert_eq!(
        rows[5].state,
        AgentState::Done(Some(AgentTurnEnding::Answered))
    );
    assert_eq!(rows[5].elapsed, "2m ago");
    assert_eq!(rows[6].elapsed, "stopped 55m ago");
}

#[test]
fn pinned_sessions_lead_in_the_order_they_were_pinned_and_unpin_back_into_place() {
    let session = |raw: &str| HostSession::from_key(raw).unwrap();
    let mut panel = panel(
        vec![
            agent("atlas", permission("just test"), 1),
            agent("quill", AgentActivity::Working, 2),
            agent("harbor", AgentActivity::Done(None), 3),
        ],
        Vec::new(),
    );
    assert!(panel.toggle_pin(session("harbor")));
    assert!(panel.toggle_pin(session("atlas")));
    assert!(panel.toggle_pin(session("lumen")));

    let view = panel.view(at(4), &AccountsShown::default());
    assert_eq!(sessions(&view.pinned), ["harbor", "atlas"]);
    assert!(view.pinned.iter().all(|row| row.pinned));
    assert!(view.pinned[1].ask.is_some(), "a pinned agent still asks");
    assert_eq!(sessions(&view.rows), ["quill"]);
    assert_eq!(view.needs_owner, 1);
    // A pin without an agent waits for one.
    assert_eq!(
        panel.pinned_sessions(),
        [session("harbor"), session("atlas"), session("lumen")]
    );

    assert!(!panel.toggle_pin(session("harbor")));
    let view = panel.view(at(4), &AccountsShown::default());
    assert_eq!(sessions(&view.pinned), ["atlas"]);
    assert_eq!(sessions(&view.rows), ["quill", "harbor"]);
}

#[test]
fn pins_keep_the_latest_that_fit() {
    let session = |index: usize| HostSession::from_key(&format!("s{index}")).unwrap();
    let mut panel = AgentsPanel::default();
    panel.restore_pins(
        (0..PINNED_SESSIONS_MAX + 2)
            .map(session)
            .chain([session(5)]),
    );
    assert_eq!(panel.pinned_sessions().len(), PINNED_SESSIONS_MAX);
    assert_eq!(panel.pinned_sessions()[0], session(2));
    panel.toggle_pin(session(999));
    assert_eq!(panel.pinned_sessions().len(), PINNED_SESSIONS_MAX);
    assert_eq!(panel.pinned_sessions()[0], session(3));
    assert_eq!(panel.pinned_sessions().last(), Some(&session(999)));
}

#[test]
fn a_row_titles_itself_with_the_conversation_then_its_task_then_its_session() {
    let mut conversation = agent("atlas", AgentActivity::Working, 1);
    conversation.title = Some(text("Port the ledger import"));
    conversation.tasks = vec![AgentTask {
        id: AgentTaskId::try_new("ORB-1".to_owned()).unwrap(),
        summary: Some(AgentTaskSummary {
            title: text("ledger: stream reads"),
            status: text("active"),
        }),
    }];
    let mut tasked = conversation.clone();
    tasked.session = SessionName::try_new("quill".to_owned()).unwrap();
    tasked.conversation = AgentConversationId::try_new("conversation-quill".to_owned()).unwrap();
    tasked.title = None;
    let untitled = agent("harbor", AgentActivity::Working, 1);
    let view = panel(vec![conversation, tasked, untitled], Vec::new())
        .view(at(1), &AccountsShown::default());
    let title = |session: &str| {
        view.rows
            .iter()
            .find(|row| row.session.key() == session)
            .map(|row| row.title.as_str())
    };
    assert_eq!(title("atlas"), Some("Port the ledger import"));
    assert_eq!(title("quill"), Some("ledger: stream reads"));
    assert_eq!(title("harbor"), Some("harbor"));
}

#[test]
fn waiting_rows_offer_the_answers_their_terminal_dialog_takes() {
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
    let view = panel.view(at(10), &AccountsShown::default());
    let ask = |index: usize| view.rows[index].ask.as_ref().unwrap();
    let answers = |index: usize| -> Vec<(String, AgentAnswer)> {
        ask(index)
            .answers
            .iter()
            .map(|choice| (choice.label.clone(), choice.answer.clone()))
            .collect()
    };

    assert_eq!(ask(0).headline, "Permission");
    assert_eq!(ask(0).detail, "$ just test");
    assert!(ask(0).detail_is_command);
    assert_eq!(
        answers(0),
        [
            ("Allow once".to_owned(), AgentAnswer::AllowOnce),
            ("Deny".to_owned(), AgentAnswer::Deny)
        ]
    );
    assert_eq!(ask(1).detail, "How should pipelines move?");
    assert_eq!(
        answers(1),
        [
            ("Shim".to_owned(), AgentAnswer::Option(0)),
            ("Rewrite".to_owned(), AgentAnswer::Option(1))
        ]
    );
    assert!(ask(2).open_to_answer && ask(2).answers.is_empty());
    assert!(ask(3).open_to_answer);
    assert_eq!(ask(4).headline, "Failed");
    assert_eq!(ask(4).detail, "API Error: 529 (overloaded)");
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
    let view = panel(vec![working], Vec::new()).view(at(1), &AccountsShown::default());
    let row = &view.rows[0];
    assert_eq!(row.activity, "Read: src/main.rs");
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
fn unreachable_hosts_say_why() {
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
    let view = panel.view(at(0), &AccountsShown::default());
    assert_eq!(view.unreachable, [(host("gus"), "timed out".to_owned())]);
}

#[test]
fn one_answer_at_a_time_and_a_refusal_shows_on_its_row_until_it_expires() {
    let mut panel = panel(vec![agent("atlas", permission("just test"), 1)], Vec::new());
    let key = panel.view(at(1), &AccountsShown::default()).rows[0]
        .key
        .clone();
    let ask = |view: AgentsPanelView| view.rows[0].ask.clone().unwrap();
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
    assert!(ask(panel.view(at(1), &AccountsShown::default())).answering);
    assert_eq!(panel.answer(&key, revision, AgentAnswer::Deny), None);

    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("the agent moved on since it was shown".to_owned()),
        },
        at(2),
    );
    let asked = ask(panel.view(at(2), &AccountsShown::default()));
    assert!(!asked.answering);
    assert_eq!(
        asked.notice.as_deref(),
        Some("the agent moved on since it was shown")
    );
    assert_eq!(
        ask(panel.view(at(3), &AccountsShown::default())).notice,
        None
    );

    let retried = panel.answer(&key, revision, AgentAnswer::Deny).unwrap();
    panel.reply(
        AgentReply {
            id: retried.id,
            outcome: AgentOutcome::Done,
        },
        at(3),
    );
    assert!(!ask(panel.view(at(3), &AccountsShown::default())).answering);
}

#[test]
fn a_failed_open_shows_above_the_rows() {
    let mut panel = AgentsPanel::default();
    let session = HostSession::local(SessionName::try_new("notes".to_owned()).unwrap());
    let request = panel.open(session.clone());
    assert_eq!(request.kind, AgentRequestKind::Open(session));
    let open_failed = panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("session belongs to no active project".to_owned()),
        },
        at(0),
    );
    assert!(open_failed);
    assert_eq!(
        panel
            .view(at(0), &AccountsShown::default())
            .notice
            .as_deref(),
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
        panel
            .view(at(0), &AccountsShown::default())
            .task
            .map(|task| task.state),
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
        panel.view(at(0), &AccountsShown::default()).task,
        Some(AgentTaskPopover {
            id: id("MUX-2"),
            state: AgentTaskState::Loaded(details),
        })
    );
    panel.close_task();
    assert_eq!(panel.view(at(0), &AccountsShown::default()).task, None);
}
