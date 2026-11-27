use std::{hint::black_box, time::Duration};

use criterion::{Criterion, criterion_group, criterion_main};
use mimux_models::{
    RemoteHost, SessionName,
    agents::{
        AGENT_THREADS_CLOSED_SHOWN, AGENT_THREADS_UNCLOSED_SHOWN_MAX, AGENTS_MAX, AgentActivity,
        AgentActivityRevision, AgentConversationId, AgentFailure, AgentHarness, AgentHostName,
        AgentOwnerEpoch, AgentPending, AgentStatus, AgentStatuses, AgentSubagents, AgentTaskIds,
        AgentText, AgentThread, AgentThreadHistory, AgentThreadHost, AgentThreadKey,
        AgentThreadListing, AgentThreadReviewState, AgentThreadVersion, AgentTime, AgentsSnapshot,
        RemoteHostAgents, RemoteHostAgentsObservation,
        thread_zones::{LocalReview, LocalReviews, ThreadZones},
    },
    terminal_activity::TerminalPaneId,
};

struct Fixture {
    snapshot: AgentsSnapshot,
    history: Option<AgentThreadHistory>,
    reviews: LocalReviews,
}

#[expect(
    clippy::expect_used,
    reason = "invalid synthetic fixture data should abort the benchmark"
)]
fn agent(index: usize) -> AgentStatus {
    let activity = match index % 4 {
        0 => AgentActivity::Working,
        1 => AgentActivity::Waiting(AgentPending::Input(
            AgentText::from_text("Continue?").expect("fixture text"),
        )),
        2 => AgentActivity::Done(None),
        _ => AgentActivity::Errored(AgentFailure {
            kind: AgentText::from_text("fixture-error").expect("fixture text"),
            message: None,
        }),
    };
    AgentStatus {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(format!("fixture-{index:04}"))
                .expect("fixture conversation"),
        },
        session: SessionName::try_new(format!("fixture-{index:04}")).expect("fixture session"),
        pane: TerminalPaneId::new(1),
        activity,
        activity_revision: AgentActivityRevision::new(10),
        step: None,
        turn_started_at: Some(AgentTime::from_unix_micros(
            i64::try_from(index % 17).expect("fixture index") * 1_000_000,
        )),
        activity_changed_at: AgentTime::from_unix_micros(
            i64::try_from((index * 13) % 137).expect("fixture index") * 1_000_000,
        ),
        context: None,
        tasks: Vec::new(),
        running_tool: None,
        answering: false,
        live_subagents: u32::from(index % 16 == 2),
        live_subagent_types: Vec::new(),
        prompt_cache: None,
        context_tokens: None,
        title: None,
        claude_home: None,
        silent_since: None,
        typed_answer: None,
        retrying: false,
        turn_questions: None,
    }
}

fn listing(status: &AgentStatus, owner: &AgentHostName, stale: bool) -> AgentThreadListing {
    let review_state = if matches!(
        status.activity,
        AgentActivity::Working | AgentActivity::Waiting(_)
    ) || status.is_delegating()
    {
        AgentThreadReviewState::Open
    } else {
        AgentThreadReviewState::AwaitingReview
    };
    AgentThreadListing {
        thread: AgentThread {
            key: status.thread.clone(),
            owner: owner.clone(),
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(1),
                activity_revision: status.activity_revision,
            },
            session: Some(status.session.clone()),
            pane: status.pane,
            working_directory: None,
            claude_home: None,
            title: None,
            tasks: AgentTaskIds::default(),
            activity: status.activity.clone(),
            typed_answer: None,
            turn_started_at: status.turn_started_at,
            activity_changed_at: status.activity_changed_at,
            reported_at: status.activity_changed_at,
            context: None,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: status.activity_changed_at,
            ended: None,
        },
        state: review_state,
        stale,
    }
}

#[expect(
    clippy::expect_used,
    reason = "invalid synthetic fixture data should abort the benchmark"
)]
fn fixture(live_count: usize, history_counts: Option<(usize, usize)>, reviewed: bool) -> Fixture {
    let local_host = AgentHostName::try_new("fixture-local".to_owned()).expect("fixture host");
    let remote_host = RemoteHost::try_new("fixture-remote".to_owned()).expect("fixture host");
    let remote_owner = AgentHostName::from(remote_host.clone());
    let local_count = live_count.div_ceil(2);
    let statuses: Vec<_> = (0..live_count).map(agent).collect();
    let owner = |index| {
        if index < local_count {
            &local_host
        } else {
            &remote_owner
        }
    };
    let history = history_counts.map(|(unclosed_count, closed_count)| {
        let closed_live: Vec<_> = statuses
            .iter()
            .enumerate()
            .filter(|(_, status)| matches!(status.activity, AgentActivity::Done(_)))
            .take(closed_count / 2)
            .collect();
        let mut unclosed: Vec<_> = statuses
            .iter()
            .enumerate()
            .filter(|(index, _)| !closed_live.iter().any(|(closed, _)| closed == index))
            .take(unclosed_count / 2)
            .map(|(index, status)| listing(status, owner(index), false))
            .collect();
        unclosed.extend(
            (unclosed.len()..unclosed_count)
                .map(|index| listing(&agent(10_000 + index), &remote_owner, index % 2 == 0)),
        );
        let mut closed: Vec<_> = closed_live
            .iter()
            .map(|(index, status)| listing(status, owner(*index), false))
            .collect();
        closed.extend(
            (closed.len()..closed_count)
                .map(|index| listing(&agent(20_000 + index), &remote_owner, index % 2 == 0)),
        );
        for (index, listing) in closed.iter_mut().enumerate() {
            listing.state = AgentThreadReviewState::Closed {
                at: AgentTime::from_unix_micros(
                    i64::try_from(index).expect("fixture index") * 1_000_000,
                ),
            };
        }
        unclosed.sort_by_key(|listing| std::cmp::Reverse(listing.thread.last_activity_at()));
        closed.reverse();
        AgentThreadHistory {
            unclosed,
            closed,
            hosts: vec![AgentThreadHost {
                host: local_host.clone(),
                closed_unlisted: false,
                sync: None,
            }],
        }
    });
    let mut reviews = LocalReviews::default();
    if reviewed {
        for (index, status) in statuses.iter().enumerate().take(AGENTS_MAX) {
            reviews.record(
                status.thread.clone(),
                if index % 2 == 0 {
                    LocalReview::Closed {
                        revision: status.activity_revision,
                        at: AgentTime::from_unix_micros(200_000_000),
                    }
                } else {
                    LocalReview::Reopened
                },
            );
        }
    }
    Fixture {
        snapshot: AgentsSnapshot {
            local: AgentStatuses::try_new(statuses[..local_count].to_vec())
                .expect("fixture agents"),
            remote_hosts: vec![RemoteHostAgents {
                host: remote_host,
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(statuses[local_count..].to_vec())
                        .expect("fixture agents"),
                ),
                connection: mimux_models::RemoteHostConnection::default(),
            }],
        },
        history,
        reviews,
    }
}

#[cfg(target_os = "linux")]
fn bench_panel_view_and_counts(
    criterion: &mut Criterion,
    name: &str,
    fixture: &Fixture,
    expected: mimux_models::agents::thread_zones::AgentThreadCounts,
) {
    use mimux_gui::window_shell::agents::AgentsPanel;
    use mimux_wire::usage_display::UsageDisplayChoices;

    let mut panel = AgentsPanel::default();
    panel.observe(fixture.snapshot.clone());
    if let Some(history) = fixture.history.clone() {
        panel.observe_threads(history);
    }
    let now = AgentTime::from_unix_micros(300_000_000);
    let choices = UsageDisplayChoices::default();
    assert_eq!(panel.needs_owner(), expected.needs_owner);
    assert_eq!(panel.to_review(), expected.to_review);
    criterion.bench_function(&format!("panel-view-and-counts/{name}"), |bench| {
        bench.iter(|| {
            black_box((
                panel.view(black_box(now), black_box(&choices)),
                panel.needs_owner(),
                panel.to_review(),
            ))
        });
    });
}

fn agents(criterion: &mut Criterion) {
    for (name, fixture, expected) in [
        ("live8", fixture(8, None, false), [4, 1, 3, 0]),
        (
            "live8-history32",
            fixture(8, Some((16, 16)), false),
            [4, 6, 5, 15],
        ),
        (
            "live128-history150",
            fixture(
                AGENTS_MAX * 2,
                Some((AGENT_THREADS_UNCLOSED_SHOWN_MAX, AGENT_THREADS_CLOSED_SHOWN)),
                false,
            ),
            [64, 28, 56, 43],
        ),
        (
            "live128-history150-reviews64",
            fixture(
                AGENTS_MAX * 2,
                Some((AGENT_THREADS_UNCLOSED_SHOWN_MAX, AGENT_THREADS_CLOSED_SHOWN)),
                true,
            ),
            [64, 28, 56, 43],
        ),
    ] {
        let zones = ThreadZones::new(
            &fixture.snapshot,
            fixture.history.as_ref(),
            &fixture.reviews,
        );
        assert_eq!(
            [
                zones.needs_owner.len(),
                zones.to_review.len(),
                zones.working.len(),
                zones.closed.len(),
            ],
            expected,
        );
        criterion.bench_function(&format!("thread-zones/{name}"), |bench| {
            bench.iter(|| {
                black_box(ThreadZones::new(
                    black_box(&fixture.snapshot),
                    black_box(fixture.history.as_ref()),
                    black_box(&fixture.reviews),
                ))
            });
        });
        #[cfg(target_os = "linux")]
        if !name.ends_with("reviews64") {
            bench_panel_view_and_counts(criterion, name, &fixture, zones.counts());
        }
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(50)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = agents
}
criterion_main!(benches);
