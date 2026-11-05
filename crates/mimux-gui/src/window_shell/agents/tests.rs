use mimux_models::{
    SessionName,
    agents::{
        AgentContextUse, AgentConversationId, AgentFailure, AgentQuestion, AgentQuestions,
        AgentStatus, AgentStatuses, AgentStep, AgentTask, AgentTaskSummary, AgentText,
        AgentThreadKey, AgentToolName, AgentTurnEnding, RemoteHostAgents,
        RemoteHostAgentsObservation,
    },
    apps::items::{
        AppFeedState, AppItem, AppItemDetail, AppItemId, AppItemState, AppItemTitle, AppItems,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::usage_display::UsageDisplayChoices;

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
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(format!("conversation-{name}")).unwrap(),
        },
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

/// The needs-you zone's agents, without the apps' items among them.
fn needing(view: &AgentsPanelView) -> Vec<AgentRowView> {
    view.needing_owner
        .iter()
        .filter_map(NeedsYouRow::agent)
        .cloned()
        .collect()
}

#[test]
fn agents_that_need_the_owner_come_first_then_working_then_done() {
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
    assert_eq!(sessions(&view.done), ["harbor-2", "harbor"]);
    let rows: Vec<&AgentRowView> = view.rows().collect();
    assert_eq!(rows[0].key.host, Some(host("gus")));
    assert_eq!(rows[3].elapsed, "50m");
    assert_eq!(rows[1].elapsed, "15m");
    // Only agents that need the owner ask anything of them, which their last line says.
    assert!(rows[..3].iter().all(|row| row.ask.is_some()));
    assert!(rows[3..].iter().all(|row| row.ask.is_none()));
    assert_eq!(rows[1].activity, "just test -p upload");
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
            agent("harbor", AgentActivity::Done(None), 3),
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
    assert_eq!(sessions(&view.done), ["harbor"]);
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
fn only_the_less_common_makers_agents_show_a_mark() {
    let codex = |name: &str| {
        let mut codex = agent(name, AgentActivity::Working, 1);
        codex.thread.harness = AgentHarness::Codex;
        codex
    };
    let shown = |agents: Vec<AgentStatus>| -> Vec<String> {
        panel(agents, Vec::new())
            .view(at(2), &UsageDisplayChoices::default())
            .rows()
            .filter(|row| row.shows_maker)
            .map(|row| row.session.key())
            .collect()
    };
    let claude = |name: &str| agent(name, AgentActivity::Working, 1);

    assert_eq!(
        shown(vec![claude("atlas"), claude("quill")]),
        Vec::<String>::new()
    );
    assert_eq!(
        shown(vec![claude("atlas"), claude("quill"), codex("tide")]),
        ["tide"]
    );
    assert_eq!(
        shown(vec![claude("atlas"), codex("tide"), codex("fern")]),
        ["atlas"]
    );
    assert_eq!(shown(vec![claude("atlas"), codex("tide")]), ["tide"]);
}

#[test]
fn a_row_warns_of_its_context_use_from_70_percent() {
    let warning = |percent: u8| {
        let mut working = agent("atlas", AgentActivity::Working, 1);
        working.context = AgentContextUse::try_new(percent).ok();
        panel(vec![working], Vec::new())
            .view(at(2), &UsageDisplayChoices::default())
            .working[0]
            .context_percent_warning()
    };
    assert_eq!(warning(69), None);
    assert_eq!(warning(70), Some(70));
    assert_eq!(warning(84), Some(84));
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
    assert!(ask(2).open_to_answer && ask(2).answers.is_empty());
    assert!(ask(3).open_to_answer);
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
    let view = panel(vec![working], Vec::new()).view(at(1), &UsageDisplayChoices::default());
    let row = &view.working[0];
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
            .view(at(0), &UsageDisplayChoices::default())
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
            .view(at(0), &UsageDisplayChoices::default())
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
        panel.view(at(0), &UsageDisplayChoices::default()).task,
        Some(AgentTaskPopover {
            id: id("MUX-2"),
            state: AgentTaskState::Loaded(details),
        })
    );
    panel.close_task();
    assert_eq!(
        panel.view(at(0), &UsageDisplayChoices::default()).task,
        None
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
    panel.toggle_pin(HostSession::local(
        SessionName::try_new("quill".to_owned()).unwrap(),
    ));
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

    let request = panel.reveal(&shown.key, shown.link.clone());

    assert_eq!(
        request.kind,
        AgentRequestKind::Reveal {
            app: AppId::try_new("rounds".to_owned()).unwrap(),
            link: AppLink::try_new("rounds/a/".to_owned()).unwrap(),
        }
    );
    let failed = AgentReply {
        id: request.id,
        outcome: AgentOutcome::RevealFailed(AppRevealFailure::AppStopped),
    };
    assert!(!panel.reply(failed, at(2)), "the panel is already open");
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

    let retried = panel.reveal(&shown.key, shown.link.clone());
    let failed = AgentReply {
        id: retried.id,
        outcome: AgentOutcome::RevealFailed(AppRevealFailure::ServerOutdated),
    };
    panel.reply(failed, at(2));
    let revealed = panel.reveal(&shown.key, shown.link);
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
