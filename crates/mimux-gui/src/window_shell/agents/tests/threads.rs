//! Zones of live agents joined with the thread history, Close, Reopen, and Resume, and what each
//! row mode shows.

use mimux_models::{
    agents::{
        AgentConversationId, AgentHostName, AgentHostSync, AgentOwnerEpoch, AgentResumedSession,
        AgentResumedSessionKind, AgentStatuses, AgentSubagent, AgentSubagentId, AgentSubagentType,
        AgentSubagents, AgentTaskIds, AgentThread, AgentThreadEnd, AgentThreadEndReason,
        AgentThreadHistory, AgentThreadHost, AgentThreadKey, AgentThreadListing,
        AgentThreadReviewState, AgentThreadVersion, AgentWorkingDirectory, RemoteHostAgents,
        RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::usage_display::{SidebarAgentRows, UsageDisplayChoices};

use super::{agent, at, failed, host, panel, permission};
use crate::{
    test_fixtures::session_name,
    window_shell::agents::{
        AgentActivity, AgentActivityRevision, AgentHarness, AgentKey, AgentOutcome, AgentReply,
        AgentReplyEffect, AgentRequest, AgentRequestKind, AgentResumeStage, AgentReviewAction,
        AgentRowFreshness, AgentRowLines, AgentRowTitle, AgentRowView, AgentState, AgentTaskLine,
        AgentTurnEnding, AgentZone, AgentsPanel, AgentsPanelView, HostSession,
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
fn thread(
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

fn awaiting(thread: AgentThread) -> AgentThreadListing {
    listing(thread, AgentThreadReviewState::AwaitingReview, false)
}

fn closed_at(thread: AgentThread, minute: i64) -> AgentThreadListing {
    listing(
        thread,
        AgentThreadReviewState::Closed { at: at(minute) },
        false,
    )
}

/// This machine is `tower`, connected to `gus` and not to `atlas`.
fn history(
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
fn an_ended_thread_offers_resume_even_while_its_last_session_runs() {
    let orbit = || {
        ended(
            thread("orbit", "tower", AgentActivity::Done(None), 5, 10),
            AgentThreadEndReason::SessionEnd,
            12,
        )
    };
    let resumable = |panel: &AgentsPanel| {
        view(panel, 20)
            .to_review
            .into_iter()
            .find(|row| row.key == local_key("orbit"))
            .unwrap()
            .resumable
    };
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(vec![awaiting(orbit())], Vec::new()));
    assert!(resumable(&panel));

    let mut without_directory = orbit();
    without_directory.working_directory = None;
    panel.observe_threads(history(vec![awaiting(without_directory)], Vec::new()));
    assert!(!resumable(&panel));

    let not_ended = thread("orbit", "tower", AgentActivity::Done(None), 5, 10);
    panel.observe_threads(history(vec![awaiting(not_ended)], Vec::new()));
    assert!(!resumable(&panel));

    // Another agent took over the session after the thread's agent left it.
    let mut neighbor = done("other", 15);
    neighbor.session = session_name("orbit");
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![neighbor]).unwrap(),
        remote_hosts: Vec::new(),
    });
    panel.observe_threads(history(vec![awaiting(orbit())], Vec::new()));
    assert!(
        resumable(&panel),
        "its host resumes it in another session while this one runs"
    );
}

#[test]
fn a_closed_thread_that_ended_offers_resume_from_its_menu() {
    let exited = ended(
        thread(
            "orbit",
            "tower",
            AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            5,
            10,
        ),
        AgentThreadEndReason::SessionEnd,
        12,
    );
    let settled = thread("ember", "tower", AgentActivity::Done(None), 3, 5);
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(
        Vec::new(),
        vec![closed_at(exited, 12), closed_at(settled, 6)],
    ));
    panel.toggle_closed();
    let view = view(&panel, 20);
    let resumable: Vec<(String, bool)> = view
        .closed
        .iter()
        .map(|row| (row.session.key(), row.resumable))
        .collect();
    assert_eq!(
        resumable,
        [("orbit".to_owned(), true), ("ember".to_owned(), false)],
        "only a thread that ended can resume"
    );
    assert!(panel.ask_resume(&local_key("orbit")));
    assert_eq!(
        panel.resume_prompt().unwrap().command,
        "claude --resume conversation-orbit"
    );
}

#[test]
fn closing_moves_a_row_immediately_and_the_history_settles_it() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    panel.observe_threads(history(
        vec![awaiting(thread(
            "ember",
            "tower",
            AgentActivity::Done(None),
            3,
            20,
        ))],
        Vec::new(),
    ));
    let row = view(&panel, 30).to_review[0].clone();

    assert_eq!(panel.to_review(), 1);
    let request = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    assert_eq!(
        request.kind,
        AgentRequestKind::Close(row.key.thread.clone())
    );
    assert!(
        panel.close_thread(&row.key, row.revision, at(30)).is_none(),
        "one review at a time"
    );
    let pending = view(&panel, 30);
    assert_eq!(pending.to_review, [] as [AgentRowView; 0]);
    assert_eq!(sessions(&pending.closed), ["ember"]);
    assert!(pending.closed[0].reviewing);
    assert_eq!(panel.to_review(), 0);
    assert!(panel.reopen_thread(&row.key).is_none());
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Done,
        },
        at(31),
    );
    let moved = view(&panel, 32);
    assert_eq!(moved.to_review.len(), 0);
    assert_eq!(sessions(&moved.closed), ["ember"]);
    assert_eq!(moved.closed[0].elapsed, "2m ago");
    assert!(!moved.closed[0].reviewing);

    panel.observe_threads(history(
        Vec::new(),
        vec![closed_at(
            thread("ember", "tower", AgentActivity::Done(None), 3, 20),
            31,
        )],
    ));
    assert_eq!(sessions(&view(&panel, 33).closed), ["ember"]);

    // A new turn bumps its revision past the review, so it works again.
    let mut working = agent("ember", AgentActivity::Working, 40);
    working.activity_revision = AgentActivityRevision::new(4);
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![working]).unwrap(),
        remote_hosts: Vec::new(),
    });
    let reopened = view(&panel, 41);
    assert_eq!(sessions(&reopened.working), ["ember"]);
    assert_eq!(reopened.closed.len(), 0);
}

#[test]
fn a_close_the_history_has_not_confirmed_still_yields_to_a_new_turn() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    let row = view(&panel, 30).to_review[0].clone();
    let request = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Done,
        },
        at(31),
    );
    assert_eq!(sessions(&view(&panel, 31).closed), ["ember"]);
    let mut answered = done("ember", 45);
    answered.activity_revision = AgentActivityRevision::new(5);
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![answered]).unwrap(),
        remote_hosts: Vec::new(),
    });
    assert_eq!(sessions(&view(&panel, 46).to_review), ["ember"]);
}

#[test]
fn a_failed_close_restores_its_row_and_says_why() {
    let mut panel = panel(vec![agent("fern", failed(), 20)], Vec::new());
    let row = super::needing(&view(&panel, 30))[0].clone();
    assert_eq!(row.review_action(), Some(AgentReviewAction::Close));
    assert_eq!(panel.needs_owner(), 1);
    let request = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    assert_eq!(sessions(&view(&panel, 30).closed), ["fern"]);
    assert_eq!(panel.needs_owner(), 0);
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("the server is restarting".to_owned()),
        },
        at(30),
    );
    let view = view(&panel, 30);
    let row = &super::needing(&view)[0];
    assert_eq!(
        row.ask.as_ref().and_then(|ask| ask.notice.as_deref()),
        Some("Couldn't close it: the server is restarting")
    );
    assert_eq!(view.closed.len(), 0);
    assert_eq!(panel.needs_owner(), 1);
}

#[test]
fn reopening_moves_a_closed_row_back_to_review() {
    let mut panel = panel(Vec::new(), Vec::new());
    let ember = thread("ember", "tower", AgentActivity::Done(None), 3, 20);
    panel.observe_threads(history(Vec::new(), vec![closed_at(ember.clone(), 25)]));
    let row = view(&panel, 30).closed[0].clone();
    assert_eq!(row.review_action(), Some(AgentReviewAction::Reopen));
    assert!(!row.resumable);

    let request = panel.reopen_thread(&row.key).unwrap();
    assert_eq!(
        request.kind,
        AgentRequestKind::Reopen(row.key.thread.clone())
    );
    assert_eq!(sessions(&view(&panel, 30).to_review), ["ember"]);
    assert!(view(&panel, 30).to_review[0].reviewing);
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Done,
        },
        at(30),
    );
    assert_eq!(sessions(&view(&panel, 30).to_review), ["ember"]);
    panel.observe_threads(history(vec![awaiting(ember)], Vec::new()));
    let view = view(&panel, 31);
    assert_eq!(sessions(&view.to_review), ["ember"]);
    assert_eq!(view.closed.len(), 0);
}

#[test]
fn pending_reviews_survive_history_updates_and_yield_to_new_activity() {
    let mut panel = panel(vec![done("ember", 20), done("orbit", 21)], Vec::new());
    let initial = || {
        history(
            vec![
                awaiting(thread("ember", "tower", AgentActivity::Done(None), 3, 20)),
                awaiting(thread("orbit", "tower", AgentActivity::Done(None), 3, 21)),
            ],
            Vec::new(),
        )
    };
    panel.observe_threads(initial());
    let rows = view(&panel, 30).to_review;
    let ember = rows
        .iter()
        .find(|row| row.key == local_key("ember"))
        .unwrap();
    let orbit = rows
        .iter()
        .find(|row| row.key == local_key("orbit"))
        .unwrap();
    let ember_close = panel
        .close_thread(&ember.key, ember.revision, at(30))
        .unwrap();
    let orbit_close = panel
        .close_thread(&orbit.key, orbit.revision, at(31))
        .unwrap();
    panel.observe_threads(initial());
    assert_eq!(sessions(&view(&panel, 31).closed), ["orbit", "ember"]);
    assert_eq!(panel.to_review(), 0);

    let mut next_turn = done("ember", 32);
    next_turn.activity_revision = AgentActivityRevision::new(4);
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![next_turn, done("orbit", 21)]).unwrap(),
        remote_hosts: Vec::new(),
    });
    assert_eq!(sessions(&view(&panel, 32).to_review), ["ember"]);
    assert_eq!(panel.to_review(), 1);

    panel.reply(
        AgentReply {
            id: ember_close.id,
            outcome: AgentOutcome::Done,
        },
        at(33),
    );
    panel.reply(
        AgentReply {
            id: orbit_close.id,
            outcome: AgentOutcome::Failed("review was not saved".to_owned()),
        },
        at(33),
    );
    let settled = view(&panel, 33);
    assert_eq!(settled.closed, [] as [AgentRowView; 0]);
    assert_eq!(sessions(&settled.to_review), ["ember", "orbit"]);
    assert_eq!(panel.to_review(), 2);
    assert!(settled.to_review.iter().all(|row| !row.reviewing));
}

#[test]
fn a_failed_reopen_restores_the_previously_confirmed_close() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    let row = view(&panel, 30).to_review[0].clone();
    let close = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    panel.reply(
        AgentReply {
            id: close.id,
            outcome: AgentOutcome::Done,
        },
        at(30),
    );
    let reopen = panel.reopen_thread(&row.key).unwrap();
    assert_eq!(sessions(&view(&panel, 31).to_review), ["ember"]);
    assert_eq!(panel.to_review(), 1);

    panel.reply(
        AgentReply {
            id: reopen.id,
            outcome: AgentOutcome::Failed("the server is restarting".to_owned()),
        },
        at(31),
    );
    let restored = view(&panel, 31);
    assert_eq!(restored.to_review, [] as [AgentRowView; 0]);
    assert_eq!(sessions(&restored.closed), ["ember"]);
    assert_eq!(panel.to_review(), 0);
    assert_eq!(
        restored.closed[0].notice.as_deref(),
        Some("Couldn't reopen it: the server is restarting")
    );
}

#[test]
fn a_reopen_acknowledgement_survives_the_previous_closes_delayed_history() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    let ember = thread("ember", "tower", AgentActivity::Done(None), 3, 20);
    panel.observe_threads(history(vec![awaiting(ember.clone())], Vec::new()));
    let row = view(&panel, 30).to_review[0].clone();
    let close = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    panel.reply(
        AgentReply {
            id: close.id,
            outcome: AgentOutcome::Done,
        },
        at(30),
    );
    let reopen = panel.reopen_thread(&row.key).unwrap();
    panel.reply(
        AgentReply {
            id: reopen.id,
            outcome: AgentOutcome::Done,
        },
        at(31),
    );

    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![done("ember", 20)]).unwrap(),
        remote_hosts: Vec::new(),
    });
    panel.observe_threads(history(Vec::new(), vec![closed_at(ember.clone(), 30)]));
    assert_eq!(sessions(&view(&panel, 31).to_review), ["ember"]);
    assert_eq!(panel.to_review(), 1);
    assert_eq!(view(&panel, 31).closed, [] as [AgentRowView; 0]);

    panel.observe_threads(history(vec![awaiting(ember)], Vec::new()));
    assert_eq!(sessions(&view(&panel, 32).to_review), ["ember"]);
}

/// A panel listing two ended threads: this machine's orbit, titled, and gus's Codex tide.
fn resumable_threads() -> AgentsPanel {
    let mut panel = panel(Vec::new(), Vec::new());
    let mut orbit = ended(
        thread("orbit", "tower", AgentActivity::Done(None), 5, 10),
        AgentThreadEndReason::ProcessGone,
        12,
    );
    orbit.title = mimux_models::agents::AgentText::from_text("Profile the sync worker");
    let mut tide = ended(
        thread("tide", "gus", AgentActivity::Done(None), 5, 10),
        AgentThreadEndReason::PaneClosed,
        11,
    );
    tide.key.harness = AgentHarness::Codex;
    panel.observe_threads(history(vec![awaiting(orbit), awaiting(tide)], Vec::new()));
    panel
}

fn resumed(
    panel: &mut AgentsPanel,
    id: super::AgentRequestId,
    session: &str,
    kind: AgentResumedSessionKind,
    minute: i64,
) -> AgentReplyEffect {
    panel.reply(
        AgentReply {
            id,
            outcome: AgentOutcome::Resumed(AgentResumedSession {
                session: session_name(session),
                kind,
            }),
        },
        at(minute),
    )
}

/// Confirms the Resume confirmation, which asks to resume its thread.
fn confirm_resume(panel: &mut AgentsPanel) -> AgentRequest {
    panel.confirm_resume().unwrap()
}

#[test]
fn resuming_asks_first_naming_where_and_how_then_opens_the_session_it_resumed_in() {
    let mut panel = resumable_threads();
    assert!(!panel.ask_resume(&local_key("missing")));
    assert!(panel.resume_prompt().is_none());
    assert!(panel.ask_resume(&local_key("orbit")));
    let prompt = panel.resume_prompt().unwrap();
    assert_eq!(prompt.title, "Profile the sync worker");
    assert_eq!(prompt.host, "this machine (tower)");
    assert_eq!(prompt.directory, "/work/orbit");
    assert_eq!(prompt.command, "claude --resume conversation-orbit");
    assert_eq!(prompt.stage, AgentResumeStage::Ready { error: None });
    assert_eq!(
        view(&panel, 20).resume.as_ref(),
        Some(&prompt),
        "the view carries the confirmation"
    );

    let request = confirm_resume(&mut panel);
    assert_eq!(
        request.kind,
        AgentRequestKind::Resume(mimux_wire::agents::AgentResumeRequest {
            host: None,
            thread: thread_key("orbit"),
        })
    );
    assert!(panel.confirm_resume().is_none(), "one resume at a time");
    assert_eq!(
        panel.resume_prompt().unwrap().stage,
        AgentResumeStage::Resuming
    );
    let effect = resumed(
        &mut panel,
        request.id,
        "orbit-3",
        AgentResumedSessionKind::Project,
        20,
    );
    assert_eq!(
        effect,
        AgentReplyEffect::OpenResumed {
            session: HostSession::from_key("orbit-3").unwrap(),
            kind: AgentResumedSessionKind::Project,
        }
    );
    assert!(panel.resume_prompt().is_none());
    let row = view(&panel, 20)
        .to_review
        .into_iter()
        .find(|row| row.key == local_key("orbit"))
        .unwrap();
    assert_eq!(row.activity, "Resumed in orbit-3");
    assert!(
        !row.resumable,
        "its server refuses another resume for a while"
    );
}

#[test]
fn a_failed_resume_leaves_another_try_and_another_hosts_opens_there() {
    let mut panel = resumable_threads();
    let tide = AgentKey {
        host: Some(host("gus")),
        thread: AgentThreadKey {
            harness: AgentHarness::Codex,
            ..thread_key("tide")
        },
    };
    assert!(panel.ask_resume(&tide));
    let prompt = panel.resume_prompt().unwrap();
    assert_eq!(prompt.host, "gus");
    assert_eq!(prompt.command, "codex resume conversation-tide");
    let request = confirm_resume(&mut panel);
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("gus did not answer".to_owned()),
        },
        at(21),
    );
    assert_eq!(
        panel.resume_prompt().unwrap().stage,
        AgentResumeStage::Ready {
            error: Some("gus did not answer".to_owned())
        }
    );

    let request = confirm_resume(&mut panel);
    panel.cancel_resume();
    assert!(panel.resume_prompt().is_none());
    let effect = resumed(
        &mut panel,
        request.id,
        "codex-1",
        AgentResumedSessionKind::Scratch,
        22,
    );
    assert_eq!(
        effect,
        AgentReplyEffect::OpenResumed {
            session: HostSession::from_key("gus:codex-1").unwrap(),
            kind: AgentResumedSessionKind::Scratch,
        },
        "a resume the owner dismissed still opens its session"
    );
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
