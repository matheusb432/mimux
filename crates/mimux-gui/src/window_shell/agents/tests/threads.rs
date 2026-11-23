//! Zones of live agents joined with the thread history, Close, Reopen, and Resume, and what each
//! row mode shows.

use mimux_models::{
    agents::{
        AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentHostName,
        AgentHostSync, AgentOwnerEpoch, AgentResumedSession, AgentResumedSessionKind,
        AgentStatuses, AgentSubagent, AgentSubagentId, AgentSubagentType, AgentSubagents,
        AgentTaskIds, AgentThread, AgentThreadEnd, AgentThreadEndReason, AgentThreadHistory,
        AgentThreadHost, AgentThreadKey, AgentThreadListing, AgentThreadReviewState,
        AgentThreadVersion, AgentTurnEnding, AgentWorkingDirectory, RemoteHostAgents,
        RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::usage_display::{SidebarAgentRows, UsageDisplayChoices};

use super::{agent, at, failed, host, panel, permission};
use crate::{
    test_fixtures::session_name,
    window_shell::agents::{
        AgentKey, AgentOutcome, AgentReply, AgentReplyEffect, AgentRequest, AgentRequestKind,
        AgentResumeStage, AgentReviewAction, AgentRowFreshness, AgentRowLines, AgentRowTitle,
        AgentRowView, AgentState, AgentTaskLine, AgentZone, AgentsPanel, AgentsPanelView,
        HostSession,
    },
};

fn view(panel: &AgentsPanel, minute: i64) -> AgentsPanelView {
    panel.view(at(minute), &UsageDisplayChoices::default())
}

fn sessions(rows: &[AgentRowView]) -> Vec<String> {
    rows.iter().map(|row| row.session.key()).collect()
}

fn thread_key(name: &str) -> AgentThreadKey {
    AgentThreadKey {
        harness: AgentHarness::ClaudeCode,
        conversation: AgentConversationId::try_new(format!("conversation-{name}")).unwrap(),
    }
}

fn local_key(name: &str) -> AgentKey {
    AgentKey {
        host: None,
        thread: thread_key(name),
    }
}

/// `name`'s thread as `owner` holds it at `revision`, last active at `minute`.
pub(in crate::window_shell::agents) fn thread(
    name: &str,
    owner: &str,
    activity: AgentActivity,
    revision: u64,
    minute: i64,
) -> AgentThread {
    AgentThread {
        key: thread_key(name),
        owner: AgentHostName::try_new(owner.to_owned()).unwrap(),
        version: AgentThreadVersion {
            owner_epoch: AgentOwnerEpoch::new(1),
            activity_revision: AgentActivityRevision::new(revision),
        },
        session: Some(session_name(name)),
        pane: TerminalPaneId::new(1),
        working_directory: AgentWorkingDirectory::try_new(format!("/work/{name}")).ok(),
        claude_home: None,
        title: None,
        tasks: AgentTaskIds::default(),
        activity,
        typed_answer: None,
        turn_started_at: None,
        activity_changed_at: at(minute),
        reported_at: at(minute),
        context: None,
        context_tokens: None,
        subagents: AgentSubagents::default(),
        first_seen_at: at(0),
        ended: None,
    }
}

fn ended(mut thread: AgentThread, reason: AgentThreadEndReason, minute: i64) -> AgentThread {
    thread.ended = Some(AgentThreadEnd {
        at: at(minute),
        reason,
    });
    thread
}

fn listing(
    thread: AgentThread,
    state: AgentThreadReviewState,
    from_host_not_connected: bool,
) -> AgentThreadListing {
    AgentThreadListing {
        thread,
        state,
        stale: from_host_not_connected,
    }
}

pub(in crate::window_shell::agents) fn awaiting(thread: AgentThread) -> AgentThreadListing {
    listing(thread, AgentThreadReviewState::AwaitingReview, false)
}

pub(in crate::window_shell::agents) fn closed_at(
    thread: AgentThread,
    minute: i64,
) -> AgentThreadListing {
    listing(
        thread,
        AgentThreadReviewState::Closed { at: at(minute) },
        false,
    )
}

/// This machine is `tower`, connected to `gus` and not to `atlas`.
pub(in crate::window_shell::agents) fn history(
    unclosed: Vec<AgentThreadListing>,
    closed: Vec<AgentThreadListing>,
) -> AgentThreadHistory {
    let host = |name: &str, sync| AgentThreadHost {
        host: AgentHostName::try_new(name.to_owned()).unwrap(),
        closed_unlisted: false,
        sync,
    };
    AgentThreadHistory {
        unclosed,
        closed,
        hosts: vec![
            host("tower", None),
            host("gus", Some(AgentHostSync::Synced)),
            host("atlas", Some(AgentHostSync::Unreachable("down".to_owned()))),
        ],
    }
}

fn done(name: &str, minute: i64) -> mimux_models::agents::AgentStatus {
    agent(
        name,
        AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        minute,
    )
}

fn subagent(id: &str, agent_type: Option<&str>) -> AgentSubagent {
    AgentSubagent {
        id: AgentSubagentId::try_new(id.to_owned()).unwrap(),
        agent_type: agent_type.map(|raw| AgentSubagentType::try_new(raw.to_owned()).unwrap()),
    }
}

#[test]
fn a_delegating_agent_works_with_its_subagents_types_and_never_waits_for_review() {
    let mut delegating = done("quill", 50);
    delegating.turn_started_at = Some(at(20));
    delegating.live_subagents = 3;
    delegating.live_subagent_types = ["general-purpose", "Explore", "general-purpose"]
        .map(|raw| AgentSubagentType::try_new(raw.to_owned()).unwrap())
        .to_vec();
    let mut working = agent("atlas", AgentActivity::Working, 40);
    working.turn_started_at = Some(at(30));
    let mut panel = panel(vec![working, delegating], Vec::new());
    // The history trails the live agent, still listing it as done.
    panel.observe_threads(history(
        vec![awaiting(thread(
            "quill",
            "tower",
            AgentActivity::Done(None),
            3,
            50,
        ))],
        Vec::new(),
    ));

    let view = view(&panel, 60);

    assert_eq!(view.to_review.len() + view.closed.len(), 0);
    assert_eq!(
        sessions(&view.working),
        ["quill", "atlas"],
        "its turn runs longest"
    );
    let row = &view.working[0];
    assert_eq!(row.state, AgentState::Working);
    assert_eq!(row.zone, AgentZone::Working);
    assert_eq!(row.activity, "3 agents running · general-purpose, Explore");
    assert_eq!(row.elapsed, "40m", "its time counts from the turn's start");
    assert_eq!(panel.to_review(), 0);
}

#[test]
fn a_listing_of_a_delegating_thread_from_a_host_not_connected_works_too() {
    let mut stale = thread("tide", "atlas", AgentActivity::Done(None), 4, 10);
    stale.subagents = AgentSubagents::new(
        [subagent("a1", Some("Explore")), subagent("a2", None)],
        [],
        None,
    );
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(
        vec![listing(stale, AgentThreadReviewState::Open, true)],
        Vec::new(),
    ));

    let view = view(&panel, 30);

    let row = &view.working[0];
    assert_eq!(row.freshness, AgentRowFreshness::Stale);
    assert_eq!(row.session.key(), "atlas:tide");
    assert_eq!(row.activity, "2 agents running · Explore");
    assert_eq!(row.state, AgentState::Working);
    assert_eq!(
        row.subagents
            .as_ref()
            .map(|subagents| subagents.count.get()),
        Some(2)
    );
}

#[test]
fn live_done_agents_wait_for_review_until_a_review_covers_what_they_show() {
    let waiting = agent("orbit", permission("just test"), 10);
    let mut panel = panel(
        vec![
            done("ember", 20),
            done("basalt", 21),
            agent("fern", failed(), 22),
            waiting,
        ],
        Vec::new(),
    );
    assert_eq!(sessions(&view(&panel, 30).to_review), ["basalt", "ember"]);

    panel.observe_threads(history(
        Vec::new(),
        vec![
            // Closed at the revision the live agent shows.
            closed_at(
                thread("ember", "tower", AgentActivity::Done(None), 3, 20),
                25,
            ),
            // Closed before the live agent's last turn.
            closed_at(
                thread("basalt", "tower", AgentActivity::Done(None), 2, 15),
                16,
            ),
            closed_at(thread("fern", "tower", failed(), 3, 22), 26),
            // A waiting agent always needs its owner.
            closed_at(thread("orbit", "tower", AgentActivity::Done(None), 3, 5), 6),
        ],
    ));
    let view = view(&panel, 30);

    assert_eq!(sessions(&view.to_review), ["basalt"]);
    assert_eq!(sessions(&view.closed), ["fern", "ember"]);
    assert!(view.closed.iter().all(|row| row.zone == AgentZone::Closed));
    assert_eq!(view.closed[0].elapsed, "4m ago", "since it closed");
    assert_eq!(super::needing(&view).len(), 1);
    assert_eq!(
        panel.needs_owner(),
        1,
        "a closed failure no longer needs the owner"
    );
    assert_eq!(panel.to_review(), 1);
}

#[test]
fn a_closed_listing_covers_a_live_agent_only_when_their_owners_match() {
    let remote = RemoteHostAgents {
        connection: mimux_models::RemoteHostConnection::default(),
        host: host("gus"),
        observation: RemoteHostAgentsObservation::Observed(
            AgentStatuses::try_new(vec![done("tide", 20)]).unwrap(),
        ),
    };
    let mut panel = panel(Vec::new(), vec![remote]);
    panel.observe_threads(history(
        Vec::new(),
        vec![closed_at(
            thread("tide", "tower", AgentActivity::Done(None), 3, 20),
            25,
        )],
    ));
    assert_eq!(sessions(&view(&panel, 30).to_review), ["gus:tide"]);

    panel.observe_threads(history(
        Vec::new(),
        vec![closed_at(
            thread("tide", "gus", AgentActivity::Done(None), 3, 20),
            25,
        )],
    ));
    let view = view(&panel, 30);
    assert_eq!(sessions(&view.closed), ["gus:tide"]);
    assert_eq!(view.closed[0].key.host, Some(host("gus")));
}

#[test]
fn listings_stand_in_only_for_threads_no_live_agent_runs() {
    let mut panel = panel(vec![done("ember", 40)], Vec::new());
    panel.observe_threads(history(
        vec![
            // The live agent shows it.
            awaiting(thread("ember", "tower", AgentActivity::Done(None), 3, 40)),
            awaiting(ended(
                thread("orbit", "tower", AgentActivity::Done(None), 5, 10),
                AgentThreadEndReason::PaneClosed,
                30,
            )),
            awaiting(thread("lumen", "gus", failed(), 2, 35)),
            // Still running on a connected host, whose live agents show it once named.
            listing(
                thread("quill", "gus", AgentActivity::Working, 2, 35),
                AgentThreadReviewState::Open,
                false,
            ),
            listing(
                thread("tide", "atlas", AgentActivity::Working, 2, 12),
                AgentThreadReviewState::Open,
                true,
            ),
            listing(
                ended(
                    thread("harbor", "atlas", AgentActivity::Done(None), 2, 5),
                    AgentThreadEndReason::SessionEnd,
                    8,
                ),
                AgentThreadReviewState::AwaitingReview,
                true,
            ),
        ],
        vec![closed_at(
            thread("fern", "tower", AgentActivity::Done(None), 1, 2),
            3,
        )],
    ));

    let view = view(&panel, 50);

    assert_eq!(
        sessions(&view.to_review),
        ["ember", "gus:lumen", "orbit", "atlas:harbor"]
    );
    assert_eq!(sessions(&view.working), ["atlas:tide"]);
    assert_eq!(sessions(&view.closed), ["fern"]);
    let orbit = &view.to_review[2];
    assert_eq!(
        orbit.state,
        AgentState::Ended(AgentThreadEndReason::PaneClosed)
    );
    assert_eq!(orbit.activity, "Pane closed");
    assert_eq!(orbit.elapsed, "ended 20m ago");
    assert_eq!(orbit.key, local_key("orbit"));
    let lumen = &view.to_review[1];
    assert_eq!(lumen.state, AgentState::Errored);
    assert_eq!(lumen.activity, "Failed: API Error: 529 (overloaded)");
    assert_eq!(lumen.key.host, Some(host("gus")));
    let harbor = &view.to_review[3];
    assert_eq!(harbor.freshness, AgentRowFreshness::Stale);
    assert!(!harbor.resumable);
    assert_eq!(view.working[0].freshness, AgentRowFreshness::Stale);
}

#[test]
fn every_end_reason_reads_as_how_the_thread_ended() {
    let reasons = [
        (AgentThreadEndReason::SessionEnd, "Session ended"),
        (AgentThreadEndReason::Clear, "Cleared"),
        (AgentThreadEndReason::PaneClosed, "Pane closed"),
        (AgentThreadEndReason::ShellReturned, "Shell returned"),
        (AgentThreadEndReason::ProcessGone, "Process gone"),
        (AgentThreadEndReason::Replaced, "Replaced in its pane"),
    ];
    for (reason, reads) in reasons {
        let mut panel = panel(Vec::new(), Vec::new());
        panel.observe_threads(history(
            vec![awaiting(ended(
                thread("orbit", "tower", AgentActivity::Working, 5, 10),
                reason,
                12,
            ))],
            Vec::new(),
        ));
        assert_eq!(view(&panel, 20).to_review[0].activity, reads);
    }
}

#[test]
fn detailed_rows_show_what_compact_rows_leave_out() {
    let task = |id: &str| mimux_models::agents::AgentTask {
        id: mimux_models::agents::AgentTaskId::try_new(id.to_owned()).unwrap(),
        summary: None,
    };
    let mut working = agent("atlas", AgentActivity::Working, 10);
    working.tasks = vec![task("ATL-0096")];
    let mut needing = agent("fern", failed(), 10);
    needing.tasks = vec![task("FRN-0012")];
    let mut panel = panel(vec![working, needing], Vec::new());
    panel.observe_threads(history(
        vec![awaiting(ended(
            thread("orbit", "tower", AgentActivity::Done(None), 5, 10),
            AgentThreadEndReason::ProcessGone,
            12,
        ))],
        vec![closed_at(
            thread("ember", "tower", AgentActivity::Done(None), 3, 5),
            6,
        )],
    ));
    let view = view(&panel, 20);
    let working = &view.working[0];
    let review = &view.to_review[0];
    let closed = &view.closed[0];
    let needs = &super::needing(&view)[0];

    let task_at =
        |lines: AgentRowLines<'_>| lines.task.map(|task| (task.task.id.to_string(), task.line));

    let detailed = working.lines(SidebarAgentRows::Detailed);
    assert_eq!(detailed.title, AgentRowTitle::Below);
    assert_eq!(detailed.activity, Some("Thinking"));
    assert_eq!(
        task_at(detailed),
        Some(("ATL-0096".to_owned(), AgentTaskLine::Activity)),
        "the task ends the row's last line"
    );
    let quiet = AgentRowView {
        activity: String::new(),
        ..working.clone()
    };
    let detailed = quiet.lines(SidebarAgentRows::Detailed);
    assert_eq!(detailed.activity, None, "an empty activity takes no line");
    assert_eq!(
        task_at(detailed),
        Some(("ATL-0096".to_owned(), AgentTaskLine::Title))
    );
    let compact = working.lines(SidebarAgentRows::Compact);
    assert_eq!(compact.title, AgentRowTitle::Below);
    assert_eq!((compact.activity, compact.task), (None, None));

    let detailed = review.lines(SidebarAgentRows::Detailed);
    assert_eq!(detailed.activity, Some("Process gone"));
    assert!(detailed.close_button);
    assert_eq!(detailed.title, AgentRowTitle::Below);
    let compact = review.lines(SidebarAgentRows::Compact);
    assert!(compact.close_button);
    assert_eq!(compact.title, AgentRowTitle::Inline);
    assert!(compact.activity.is_none());
    assert_eq!(review.review_action(), Some(AgentReviewAction::Close));

    for mode in [SidebarAgentRows::Detailed, SidebarAgentRows::Compact] {
        let lines = closed.lines(mode);
        assert_eq!(lines.title, AgentRowTitle::Inline);
        assert!(!lines.close_button && lines.activity.is_none());
        let lines = needs.lines(mode);
        assert!(lines.activity.is_none(), "its ask says what it needs");
        assert_eq!(lines.task, None, "its menu shows its task");
        assert_eq!(lines.title, AgentRowTitle::Hidden);
    }
    assert!(needs.task.is_some());
    assert_eq!(working.review_action(), None);
}

#[test]
fn the_closed_list_starts_folded_and_keeps_what_the_owner_chose() {
    let mut panel = panel(Vec::new(), Vec::new());
    assert!(!view(&panel, 1).closed_open);
    assert!(panel.toggle_closed());
    assert!(view(&panel, 1).closed_open);
    assert!(!panel.toggle_closed());
    panel.restore_closed_open(true);
    assert!(panel.closed_open());
}

mod closed_search;
mod resume;
mod reviews;
