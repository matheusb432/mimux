use mimux_models::{
    RemoteHost, RemoteHostTime,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentContextUse, AgentConversationId,
        AgentFailure, AgentPending, AgentQuestion, AgentQuestions, AgentStatus, AgentStatuses,
        AgentStep, AgentTask, AgentTaskId, AgentTaskSummary, AgentText, AgentToolName,
        AgentTurnEnding, AgentTypedAnswer, RemoteHostAgents, RemoteHostAgentsObservation,
    },
    apps::{
        AppActivationToken, AppLink,
        items::{
            AppFeedState, AppItem, AppItemDetail, AppItemId, AppItemState, AppItemTitle, AppItems,
        },
    },
};
use mimux_wire::{
    agents::AgentAnswerRequest,
    usage_display::{SidebarAgentRows, UsageDisplayChoices},
};

use super::{
    app_items::{AppRevealFailure, NeedsYouRow},
    *,
};
use crate::test_fixtures::{agent_status, host, local, session_name};

const MINUTE: i64 = 60 * 1_000_000;

fn text(raw: &str) -> AgentText {
    AgentText::from_text(raw).unwrap()
}

fn at(minutes: i64) -> AgentTime {
    AgentTime::from_unix_micros(minutes * MINUTE)
}

fn agent(name: &str, activity: AgentActivity, changed_minute: i64) -> AgentStatus {
    AgentStatus {
        activity,
        activity_revision: AgentActivityRevision::new(3),
        activity_changed_at: at(changed_minute),
        ..agent_status(name)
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
fn pending_cycles_host_tabs_then_completed_questions_and_wraps() {
    use mimux_models::agents::{AgentTurnQuestion, AgentTurnQuestions};

    let mut review = agent(
        "elm",
        AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        3,
    );
    review.turn_questions =
        AgentTurnQuestions::from_detected(vec![AgentTurnQuestion::Open(text("Which release?"))]);
    let remote = RemoteHostAgents {
        connection: mimux_models::RemoteHostConnection::default(),
        host: host("ridge"),
        observation: RemoteHostAgentsObservation::Observed(
            AgentStatuses::try_new(vec![agent("oak", question(false), 2)]).unwrap(),
        ),
    };
    let panel = panel(
        vec![
            review,
            agent("scratch-oak", question(false), 1),
            agent("oak", failed(), 4),
        ],
        vec![remote],
    );
    let next = |focused: Option<HostSession>| panel.next_pending_session(focused.as_ref());
    let ridge = HostSession::remote(host("ridge"), session_name("oak"));
    assert_eq!(next(None), Some(local("oak")));
    assert_eq!(next(Some(local("ash"))), Some(local("oak")));
    assert_eq!(next(Some(local("oak"))), Some(ridge.clone()));
    assert_eq!(next(Some(ridge)), Some(local("elm")));
    assert_eq!(next(Some(local("elm"))), Some(local("oak")));
    assert_eq!(AgentsPanel::default().next_pending_session(None), None);
}

/// The needs-you zone's agents, without the apps' items among them.
fn needing(view: &AgentsPanelView) -> Vec<AgentRowView> {
    view.needing_owner
        .iter()
        .filter_map(NeedsYouRow::agent)
        .cloned()
        .collect()
}

#[test]
fn agents_that_need_the_owner_come_first_then_threads_to_review_then_working() {
    let mut working_long = agent("atlas", AgentActivity::Working, 50);
    working_long.turn_started_at = Some(at(10));
    let mut working_short = agent("quill", AgentActivity::Working, 55);
    working_short.turn_started_at = Some(at(40));
    let remote = RemoteHostAgents {
        connection: mimux_models::RemoteHostConnection::default(),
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

    let view = panel.view(at(60), &UsageDisplayChoices::default());

    assert_eq!(panel.needs_owner(), 3);
    assert_eq!(view.total(), 7);
    assert_eq!(
        sessions(&needing(&view)),
        ["gus:lumen-2", "atlas-2", "lumen"]
    );
    assert_eq!(sessions(&view.working), ["atlas", "quill"]);
    assert_eq!(sessions(&view.to_review), ["harbor-2", "harbor"]);
    let rows: Vec<&AgentRowView> = view.rows().collect();
    assert_eq!(rows[0].key.host, Some(host("gus")));
    assert_eq!(rows[5].elapsed, "50m");
    assert_eq!(rows[1].elapsed, "15m");
    // Only agents that need the owner ask anything of them, which their last line says.
    assert!(rows[..3].iter().all(|row| row.ask.is_some()));
    assert!(rows[3..].iter().all(|row| row.ask.is_none()));
    assert_eq!(rows[1].activity, "just test -p upload");
    assert_eq!(rows[5].activity, "Thinking");
    assert_eq!(rows[3].activity, "Finished its turn");
    assert_eq!(rows[4].activity, "Stopped");
    // Done agents say how their turn ended.
    assert_eq!(
        rows[3].state,
        AgentState::Done(Some(AgentTurnEnding::Answered))
    );
    assert_eq!(rows[3].elapsed, "2m ago");
    assert_eq!(rows[4].elapsed, "stopped 55m ago");
    let zones: Vec<AgentZone> = rows.iter().map(|row| row.zone).collect();
    assert_eq!(
        zones,
        [
            AgentZone::NeedsYou,
            AgentZone::NeedsYou,
            AgentZone::NeedsYou,
            AgentZone::ToReview,
            AgentZone::ToReview,
            AgentZone::Working,
            AgentZone::Working,
        ]
    );
}

#[test]
fn pinned_sessions_lead_their_zone_in_the_order_they_were_pinned_and_unpin_back_into_place() {
    let session = |raw: &str| HostSession::from_key(raw).unwrap();
    let working = |name: &str, started_minute: i64| {
        let mut working = agent(name, AgentActivity::Working, started_minute);
        working.turn_started_at = Some(at(started_minute));
        working
    };
    let mut panel = panel(
        vec![
            agent("atlas", permission("just test"), 1),
            working("quill", 10),
            working("fern", 20),
            working("orchard", 30),
            agent(
                "harbor",
                AgentActivity::Done(Some(AgentTurnEnding::Answered)),
                3,
            ),
        ],
        Vec::new(),
    );
    assert!(panel.toggle_pin(session("orchard")));
    assert!(panel.toggle_pin(session("fern")));
    assert!(panel.toggle_pin(session("lumen")));
    assert!(panel.toggle_pin(session("atlas")));

    let view = panel.view(at(40), &UsageDisplayChoices::default());
    assert_eq!(sessions(&view.working), ["orchard", "fern", "quill"]);
    assert!(view.working[0].pinned && view.working[1].pinned && !view.working[2].pinned);
    assert_eq!(sessions(&needing(&view)), ["atlas"]);
    assert!(needing(&view)[0].pinned);
    assert!(needing(&view)[0].ask.is_some(), "a pinned agent still asks");
    assert_eq!(sessions(&view.to_review), ["harbor"]);
    // A pin without an agent waits for one.
    assert_eq!(
        panel.pinned_sessions(),
        [
            session("orchard"),
            session("fern"),
            session("lumen"),
            session("atlas")
        ]
    );

    assert!(!panel.toggle_pin(session("orchard")));
    let view = panel.view(at(40), &UsageDisplayChoices::default());
    assert_eq!(sessions(&view.working), ["fern", "quill", "orchard"]);
}

#[test]
fn a_delegating_agent_counts_its_running_agents() {
    let activity = |running: u32| {
        let mut delegating = agent("atlas", AgentActivity::Done(None), 1);
        delegating.live_subagents = running;
        panel(vec![delegating], Vec::new())
            .view(at(2), &UsageDisplayChoices::default())
            .working[0]
            .activity
            .clone()
    };
    assert_eq!(activity(1), "1 agent running");
    assert_eq!(activity(3), "3 agents running");
}

#[test]
fn a_working_agents_row_carries_its_running_subagents_for_its_mark() {
    let subagents = |running: u32| {
        let mut working = agent("atlas", AgentActivity::Working, 1);
        working.live_subagents = running;
        let view = panel(vec![working], Vec::new()).view(at(2), &UsageDisplayChoices::default());
        let row = view.working[0].clone();
        (row.activity, row.subagents)
    };
    let (activity, marked) = subagents(2);
    assert_eq!(activity, "Thinking", "its own step stays on its line");
    assert_eq!(
        marked,
        Some(AgentRowSubagents {
            count: std::num::NonZeroU32::new(2).unwrap(),
            summary: "2 agents running".to_owned(),
        })
    );
    assert_eq!(subagents(0).1, None);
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
    tasked.session = session_name("quill");
    tasked.thread.conversation =
        AgentConversationId::try_new("conversation-quill".to_owned()).unwrap();
    tasked.title = None;
    let untitled = agent("harbor", AgentActivity::Working, 1);
    let view = panel(vec![conversation, tasked, untitled], Vec::new())
        .view(at(1), &UsageDisplayChoices::default());
    let title = |session: &str| {
        view.rows()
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
    let view = needing(&panel.view(at(10), &UsageDisplayChoices::default()));
    let ask = |index: usize| view[index].ask.as_ref().unwrap();
    let answers = |index: usize| -> Vec<(String, AgentAnswer)> {
        ask(index)
            .answers
            .iter()
            .map(|choice| (choice.label.clone(), choice.answer.clone()))
            .collect()
    };

    assert_eq!(ask(0).detail, "just test");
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
    assert!(ask(2).answers.is_empty() && ask(3).answers.is_empty());
    assert_eq!(ask(4).detail, "API Error: 529 (overloaded)");
    assert_eq!(answers(4), [("Retry turn".to_owned(), AgentAnswer::Retry)]);
    assert!((0..5).all(|index| !ask(index).answer_typed));
}

#[test]
fn a_question_whose_answer_was_typed_offers_no_more_answers() {
    let panel = panel(
        vec![AgentStatus {
            typed_answer: Some(AgentTypedAnswer::new(at(2))),
            ..agent("typed", question(false), 1)
        }],
        Vec::new(),
    );
    let view = needing(&panel.view(at(10), &UsageDisplayChoices::default()));
    let ask = view[0].ask.as_ref().unwrap();
    assert_eq!(ask.detail, "How should pipelines move?");
    assert!(ask.answers.is_empty() && ask.answer_typed);
}

#[test]
fn a_finished_turns_questions_show_on_its_row_to_review_in_every_row_mode() {
    use mimux_models::agents::{AgentTurnQuestion, AgentTurnQuestionOptions, AgentTurnQuestions};

    let mut done = agent(
        "atlas",
        AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        1,
    );
    done.turn_questions = Some(
        AgentTurnQuestions::try_new(vec![
            AgentTurnQuestion::Open(text("Should old versions be pruned?")),
            AgentTurnQuestion::Choice {
                text: text("Which store?"),
                options: AgentTurnQuestionOptions::try_new(vec![text("SQLite"), text("Files")])
                    .unwrap(),
            },
            AgentTurnQuestion::Confirmation(text("Should I start on step 1?")),
        ])
        .unwrap(),
    );
    let view = panel(vec![done], Vec::new()).view(at(2), &UsageDisplayChoices::default());
    let row = &view.to_review[0];
    let shown = |mode| {
        row.lines(mode)
            .questions
            .iter()
            .map(|question| {
                (
                    question.kind.label(),
                    question.text.as_str(),
                    question.options.join("|"),
                )
            })
            .collect::<Vec<_>>()
    };
    let expected = vec![
        ("Answer", "Should old versions be pruned?", String::new()),
        ("Choose", "Which store?", "SQLite|Files".to_owned()),
        ("Confirm", "Should I start on step 1?", String::new()),
    ];
    assert_eq!(shown(SidebarAgentRows::Detailed), expected);
    assert_eq!(shown(SidebarAgentRows::Compact), expected);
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
    let view = panel(vec![working], Vec::new()).view(at(1), &UsageDisplayChoices::default());
    let row = &view.working[0];
    assert_eq!(row.activity, "Read: src/main.rs");
    assert_eq!(row.context_percent, Some(42));
    assert_eq!(row.elapsed, "<1m");
    assert_eq!(
        row.task,
        Some(AgentLinkedTask {
            id: AgentTaskId::try_new("MUX-0290".to_owned()).unwrap(),
            title: Some("agents: report state".to_owned()),
        })
    );
}

#[test]
fn a_code_mode_rows_line_names_its_script_by_description_and_its_wait_plainly() {
    let code_mode = |tool: &str, summary: Option<&str>| {
        let mut working = agent("atlas", AgentActivity::Working, 1);
        working.step = Some(AgentStep {
            tool: AgentToolName::from_text(tool).unwrap(),
            summary: summary.and_then(AgentText::from_text),
        });
        let view = panel(vec![working], Vec::new()).view(at(1), &UsageDisplayChoices::default());
        view.working[0].activity.clone()
    };
    assert_eq!(
        code_mode("REPL", Some("Survey the readers")),
        "Survey the readers"
    );
    assert_eq!(code_mode("REPL", None), "Running a script");
    assert_eq!(code_mode("Poll", None), "Waiting for results");
}

#[test]
fn a_rows_time_is_tinted_while_it_works_waits_or_failed_and_once_its_turn_finished() {
    let panel = panel(
        vec![
            agent("atlas", AgentActivity::Working, 50),
            agent("lumen", failed(), 20),
            agent("quill", permission("just test"), 45),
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
        Vec::new(),
    );

    let view = panel.view(at(60), &UsageDisplayChoices::default());

    let tones: Vec<_> = view
        .rows()
        .map(|row| (row.session.name().to_string(), row.elapsed_tone()))
        .collect();
    for (session, tone) in [
        ("atlas", AgentElapsedTone::Working),
        ("lumen", AgentElapsedTone::Errored),
        ("quill", AgentElapsedTone::Waiting),
        ("harbor", AgentElapsedTone::Plain),
        ("harbor-2", AgentElapsedTone::Done),
    ] {
        assert!(
            tones.contains(&(session.to_owned(), tone)),
            "{session} should read {tone:?}, got {tones:?}"
        );
    }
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
fn dormant_hosts_do_not_raise_an_agents_warning() {
    let panel = panel(
        Vec::new(),
        vec![
            RemoteHostAgents {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host("gus"),
                observation: RemoteHostAgentsObservation::Unreachable("timed out".to_owned()),
            },
            RemoteHostAgents {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host("build"),
                observation: RemoteHostAgentsObservation::Pending,
            },
        ],
    );
    let view = panel.view(at(0), &UsageDisplayChoices::default());
    assert_eq!(view.unreachable, Vec::<(RemoteHost, String)>::new());
}

#[test]
fn a_lost_host_briefly_reconnects_once_per_outage_and_reappears_on_return() {
    let mut connection = mimux_models::RemoteHostConnection::default();
    connection.observe_success(RemoteHostTime::from_unix_millis(1_000));
    connection.observe_failure(RemoteHostTime::from_unix_millis(2_000));
    let mut panel = panel(
        Vec::new(),
        vec![RemoteHostAgents {
            host: host("gus"),
            connection,
            observation: RemoteHostAgentsObservation::Unreachable("ssh diagnostics".to_owned()),
        }],
    );
    let now = |millis: i64| AgentTime::from_unix_micros(millis * 1_000);
    assert_eq!(
        panel
            .view(now(2_000), &UsageDisplayChoices::default())
            .unreachable,
        [(host("gus"), "Reconnecting…".to_owned())]
    );
    panel.snapshot.remote_hosts[0]
        .connection
        .observe_failure(RemoteHostTime::from_unix_millis(9_000));
    assert_eq!(
        panel
            .view(now(10_000), &UsageDisplayChoices::default())
            .unreachable,
        Vec::<(RemoteHost, String)>::new()
    );
    panel.snapshot.remote_hosts[0]
        .connection
        .observe_success(RemoteHostTime::from_unix_millis(11_000));
    panel.snapshot.remote_hosts[0].observation = RemoteHostAgentsObservation::Observed(
        AgentStatuses::try_new(vec![agent("alpha", AgentActivity::Working, 0)]).unwrap(),
    );
    let view = panel.view(now(11_000), &UsageDisplayChoices::default());
    assert_eq!(view.unreachable, Vec::<(RemoteHost, String)>::new());
    assert_eq!(sessions(&view.working), ["gus:alpha"]);
    panel.snapshot.remote_hosts[0]
        .connection
        .observe_failure(RemoteHostTime::from_unix_millis(12_000));
    assert_eq!(
        panel
            .view(now(12_000), &UsageDisplayChoices::default())
            .unreachable
            .len(),
        1
    );
}

#[test]
fn one_answer_at_a_time_and_a_refusal_shows_on_its_row_until_it_expires() {
    let mut panel = panel(vec![agent("atlas", permission("just test"), 1)], Vec::new());
    let key = needing(&panel.view(at(1), &UsageDisplayChoices::default()))[0]
        .key
        .clone();
    let ask = |view: AgentsPanelView| needing(&view)[0].ask.clone().unwrap();
    let revision = AgentActivityRevision::new(3);

    let request = panel
        .answer(&key, revision, AgentAnswer::AllowOnce)
        .unwrap();
    assert_eq!(
        request.kind,
        AgentRequestKind::Answer(AgentAnswerRequest {
            host: None,
            thread: key.thread.clone(),
            revision,
            answer: AgentAnswer::AllowOnce,
        })
    );
    assert!(ask(panel.view(at(1), &UsageDisplayChoices::default())).answering);
    assert_eq!(panel.answer(&key, revision, AgentAnswer::Deny), None);

    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("the agent moved on since it was shown".to_owned()),
        },
        at(2),
    );
    let asked = ask(panel.view(at(2), &UsageDisplayChoices::default()));
    assert!(!asked.answering);
    assert_eq!(
        asked.notice.as_deref(),
        Some("the agent moved on since it was shown")
    );
    assert_eq!(
        ask(panel.view(at(3), &UsageDisplayChoices::default())).notice,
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
    assert!(!ask(panel.view(at(3), &UsageDisplayChoices::default())).answering);
}

#[test]
fn failures_on_different_rows_show_side_by_side_until_each_expires() {
    let mut panel = panel(
        vec![
            agent("atlas", permission("just test"), 1),
            agent("orbit", permission("just check"), 1),
        ],
        Vec::new(),
    );
    let keys: Vec<AgentKey> = needing(&panel.view(at(1), &UsageDisplayChoices::default()))
        .into_iter()
        .map(|row| row.key)
        .collect();
    let revision = AgentActivityRevision::new(3);
    let second = |seconds: i64| AgentTime::from_unix_micros(seconds * 1_000_000);
    let refuse = |panel: &mut AgentsPanel, key: &AgentKey, message: &str, seconds| {
        let request = panel.answer(key, revision, AgentAnswer::AllowOnce).unwrap();
        panel.reply(
            AgentReply {
                id: request.id,
                outcome: AgentOutcome::Failed(message.to_owned()),
            },
            second(seconds),
        );
    };
    refuse(&mut panel, &keys[0], "atlas moved on", 60);
    refuse(&mut panel, &keys[1], "orbit moved on", 66);
    let notices = |seconds| {
        let view = panel.view(second(seconds), &UsageDisplayChoices::default());
        needing(&view)
            .into_iter()
            .map(|row| row.ask.unwrap().notice)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        notices(66),
        [
            Some("atlas moved on".to_owned()),
            Some("orbit moved on".to_owned())
        ]
    );
    assert_eq!(notices(72), [None, Some("orbit moved on".to_owned())]);
    assert_eq!(notices(78), [None, None]);
}

#[test]
fn a_failed_open_shows_above_the_rows() {
    let mut panel = AgentsPanel::default();
    let session = local("notes");
    let request = panel.open(session.clone());
    assert_eq!(request.kind, AgentRequestKind::Open(session));
    let open_failed = panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("session belongs to no active project".to_owned()),
        },
        at(0),
    );
    assert_eq!(open_failed, AgentReplyEffect::OpenFailed);
    assert_eq!(
        panel
            .view(at(0), &UsageDisplayChoices::default())
            .notice
            .as_deref(),
        Some("session belongs to no active project")
    );
}

fn app_feed(app: &str, items: &[(&str, AppItemState, Option<i64>)]) -> Arc<AppFeed> {
    let mut held = AppItems::new(None);
    for (id, state, since_minute) in items {
        held.push(AppItem {
            id: AppItemId::try_new((*id).to_owned()).unwrap(),
            title: AppItemTitle::try_new(format!("Round {id}")).unwrap(),
            detail: AppItemDetail::try_new(format!("{id} · 1 of 3 picked")).unwrap(),
            state: *state,
            since: since_minute.map(at),
            path: None,
            link: AppLink::try_new(format!("rounds/{id}/")).unwrap(),
            project: None,
        })
        .unwrap();
    }
    Arc::new(AppFeed {
        app: AppId::try_new(app.to_owned()).unwrap(),
        state: AppFeedState::Following,
        icon: None,
        items: held,
    })
}

/// The needs-you zone as session keys for agents and item IDs for items.
fn needs_you_order(view: &AgentsPanelView) -> Vec<String> {
    view.needing_owner
        .iter()
        .map(|row| match row {
            NeedsYouRow::Agent(agent) => agent.session.key(),
            NeedsYouRow::Item(item) => format!("{}/{}", item.key.app, item.key.item.as_ref()),
        })
        .collect()
}

#[test]
fn waiting_items_join_the_waiting_agents_oldest_first_after_the_pins_and_before_failures() {
    let mut panel = panel(
        vec![
            agent("quill", permission("just test"), 50),
            agent("atlas", permission("just fmt"), 10),
            agent("harbor", question(false), 40),
            agent("lumen", failed(), 5),
        ],
        Vec::new(),
    );
    panel.toggle_pin(local("quill"));
    panel.observe_app_items(vec![
        app_feed(
            "rounds",
            &[
                ("a", AppItemState::NeedsYou, Some(30)),
                ("b", AppItemState::NeedsYou, None),
                ("c", AppItemState::Done, Some(1)),
                ("d", AppItemState::Working, Some(1)),
            ],
        ),
        app_feed("other", &[("e", AppItemState::NeedsYou, Some(20))]),
    ]);
    panel.observe_app_names(vec![(
        AppId::try_new("rounds".to_owned()).unwrap(),
        AppName::try_new("Rounds".to_owned()).unwrap(),
    )]);

    let view = panel.view(at(60), &UsageDisplayChoices::default());

    assert_eq!(
        needs_you_order(&view),
        [
            "quill", "atlas", "other/e", "rounds/a", "harbor", "rounds/b", "lumen"
        ]
    );
    assert_eq!(panel.needs_owner(), 7);
    assert_eq!(view.total(), 7);
    let names: Vec<_> = view
        .items()
        .map(|item| (item.app_name.as_str(), item.elapsed.as_str()))
        .collect();
    assert_eq!(names, [("other", "40m"), ("Rounds", "30m"), ("Rounds", "")]);
    assert_eq!(view.rows().count(), 4, "items are not agents' rows");
}

#[test]
fn a_reveal_asks_for_the_items_link_and_its_row_says_why_it_failed() {
    let mut panel = AgentsPanel::default();
    panel.observe_app_items(vec![app_feed(
        "rounds",
        &[("a", AppItemState::NeedsYou, Some(1))],
    )]);
    panel.observe_app_names(vec![(
        AppId::try_new("rounds".to_owned()).unwrap(),
        AppName::try_new("Rounds".to_owned()).unwrap(),
    )]);
    let item = |panel: &AgentsPanel, minute| {
        panel
            .view(at(minute), &UsageDisplayChoices::default())
            .items()
            .next()
            .unwrap()
            .clone()
    };
    let shown = item(&panel, 2);

    let token = AppActivationToken::try_new("mutter/1".to_owned()).unwrap();

    let request = panel.reveal(&shown.key, shown.link.clone(), Some(token.clone()));

    assert_eq!(
        request.kind,
        AgentRequestKind::Reveal {
            app: AppId::try_new("rounds".to_owned()).unwrap(),
            link: AppLink::try_new("rounds/a/".to_owned()).unwrap(),
            activation_token: Some(token),
        }
    );
    let failed = AgentReply {
        id: request.id,
        outcome: AgentOutcome::RevealFailed(AppRevealFailure::AppStopped),
    };
    assert_eq!(
        panel.reply(failed, at(2)),
        AgentReplyEffect::Nothing,
        "the panel is already open"
    );
    assert_eq!(
        item(&panel, 2).notice.as_deref(),
        Some("Rounds isn't running")
    );
    assert_eq!(
        panel.view(at(2), &UsageDisplayChoices::default()).notice,
        None,
        "the failure shows on its row, not the panel's line"
    );
    assert_eq!(item(&panel, 3).notice, None, "the notice expires");

    let retried = panel.reveal(&shown.key, shown.link.clone(), None);
    let failed = AgentReply {
        id: retried.id,
        outcome: AgentOutcome::RevealFailed(AppRevealFailure::ServerOutdated),
    };
    panel.reply(failed, at(2));
    let revealed = panel.reveal(&shown.key, shown.link, None);
    panel.reply(
        AgentReply {
            id: revealed.id,
            outcome: AgentOutcome::Done,
        },
        at(2),
    );
    assert_eq!(
        item(&panel, 2).notice,
        None,
        "a reveal that worked clears it"
    );
}

#[test]
fn the_view_carries_the_agent_rows_the_settings_picker_saved() {
    let panel = panel(Vec::new(), Vec::new());
    assert_eq!(
        panel
            .view(at(1), &UsageDisplayChoices::default())
            .agent_rows,
        SidebarAgentRows::Detailed
    );
    let compact = UsageDisplayChoices {
        agent_rows: SidebarAgentRows::Compact,
        ..UsageDisplayChoices::default()
    };
    assert_eq!(
        panel.view(at(1), &compact).agent_rows,
        SidebarAgentRows::Compact
    );
}

pub(super) mod threads;
