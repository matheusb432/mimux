//! Threads restored from storage: their records, how they show and end, and the subagents their
//! hooks resume.

use super::*;

#[test]
fn a_thread_restores_into_a_record_that_projects_every_durable_field_back() {
    let live = stored_thread("tower");
    let (key, record) = AgentRecord::from_thread(live.clone());
    assert_eq!(record.thread(&key, &host()), live);

    let ended = AgentThread {
        subagents: AgentSubagents::default(),
        ended: Some(AgentThreadEnd {
            at: at(7),
            reason: AgentThreadEndReason::ProcessGone,
        }),
        ..live
    };
    let (key, record) = AgentRecord::from_thread(ended.clone());
    assert_eq!(record.thread(&key, &host()), ended);
}

#[test]
fn a_restored_thread_shows_as_it_was_and_drains_only_once_it_changes() {
    let mut registry = AgentRegistry::default();
    let mut ended = stored_thread("tower");
    ended.ended = Some(AgentThreadEnd {
        at: at(7),
        reason: AgentThreadEndReason::SessionEnd,
    });
    assert!(!registry.restore(ended));
    assert!(registry.restore(stored_thread("tower")));
    assert!(!registry.restore(stored_thread("tower")));
    assert_eq!(registry.take_dirty(&host()), []);

    let restored = registry.statuses().into_vec().remove(0);
    assert_eq!(restored.activity_revision, AgentActivityRevision::new(9));
    assert_eq!(restored.live_subagents, 1);
    assert_eq!(restored.title, Some(text("Plan the raised bed")));

    registry.apply(report_in("main", 4, 8, AgentEvent::PromptSubmitted));
    let drained = registry.take_dirty(&host());
    assert_eq!(drained.len(), 1);
    assert_eq!(
        drained[0].version,
        AgentThreadVersion {
            owner_epoch: AgentOwnerEpoch::new(2),
            activity_revision: AgentActivityRevision::new(10),
        }
    );
    assert_eq!(drained[0].first_seen_at, at(1));
}

#[test]
fn a_restored_thread_ends_once_its_pane_shows_a_shell() {
    let mut registry = AgentRegistry::default();
    assert!(registry.restore(stored_thread("tower")));
    assert!(observe(&mut registry, &[(4, "orchard", "zsh")]));
    assert!(registry.is_empty());
    assert_eq!(
        drained_ends(&mut registry),
        [(
            "main".to_owned(),
            AgentThreadEnd {
                at: at(1000),
                reason: AgentThreadEndReason::ShellReturned,
            }
        )]
    );
}

#[test]
fn subagent_hooks_keep_a_restored_thread_delegating_until_they_stop() {
    let mut registry = AgentRegistry::default();
    registry.restore(AgentThread {
        activity: AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        ..stored_thread("tower")
    });
    let in_pane = |at, event| report_in("main", 4, at, event);
    // An unknown subagent's call, older than the thread's last report, still proves it runs.
    assert_eq!(
        registry.apply(in_pane(5, tool_finished("call-9", Some("review")))),
        AgentReportOutcome::Changed
    );
    let delegating = registry.statuses().into_vec().remove(0);
    assert!(delegating.is_delegating());
    assert_eq!(delegating.live_subagents, 2);
    // A stopped subagent's late call, observed before its stop, does not count it again.
    registry.apply(in_pane(4, tool_started("call-8", "Read", Some("lint"))));
    assert_eq!(registry.statuses().as_slice()[0].live_subagents, 2);

    registry.apply(in_pane(10, AgentEvent::SubagentStopped(subagent("survey"))));
    registry.apply(in_pane(11, AgentEvent::SubagentStopped(subagent("review"))));
    let done = registry.statuses().into_vec().remove(0);
    assert!(!done.is_delegating());
    assert_eq!(
        done.activity,
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
}

#[test]
fn a_subagent_resumed_after_its_stop_counts_again_from_its_hooks() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, AgentEvent::SubagentStarted(untyped("a"))));
    registry.apply(report(5, AgentEvent::SubagentStopped(subagent("a"))));
    // A call observed before the stop is late, not a resumed run.
    registry.apply(report(4, tool_started("call-1", "Read", Some("a"))));
    assert_eq!(status(&mut registry).live_subagents, 0);
    registry.apply(report(
        6,
        AgentEvent::TurnStopped {
            background_subagents: Some(AgentSubagentIds::default()),
            message: None,
        },
    ));
    assert_eq!(
        registry.apply(report(7, tool_started("call-2", "Read", Some("a")))),
        AgentReportOutcome::Changed
    );
    let delegating = status(&mut registry);
    assert!(delegating.is_delegating());
    assert_eq!(delegating.live_subagents, 1);
    registry.apply(report(8, AgentEvent::SubagentStopped(subagent("a"))));
    assert_eq!(status(&mut registry).live_subagents, 0);
}

#[test]
fn a_turn_that_lists_a_resumed_subagent_has_not_finished() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, AgentEvent::SubagentStarted(untyped("a"))));
    registry.apply(report(5, AgentEvent::SubagentStopped(subagent("a"))));
    assert_eq!(
        registry.apply(report(
            6,
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::from_ids([subagent("a")])),
                message: None,
            },
        )),
        AgentReportOutcome::Changed
    );
    assert_eq!(status(&mut registry).live_subagents, 1);
}

#[test]
fn a_thread_a_subagents_hook_registers_works_while_that_subagent_runs() {
    let mut registry = AgentRegistry::default();
    assert_eq!(
        registry.apply(report(1, tool_finished("call-1", Some("survey")))),
        AgentReportOutcome::Changed
    );
    registry.apply(report(2, tool_started("call-2", "Grep", Some("lint"))));
    let working = status(&mut registry);
    assert_eq!(working.activity, AgentActivity::Working);
    assert_eq!(working.live_subagents, 2);
    assert_eq!(working.step.unwrap().tool.as_ref(), "Grep");

    registry.apply(report(3, AgentEvent::SubagentStopped(subagent("survey"))));
    registry.apply(report(4, AgentEvent::SubagentStopped(subagent("lint"))));
    assert_eq!(
        registry.apply(report(5, stopped())),
        AgentReportOutcome::RaisesAttention
    );
}

#[test]
fn a_turns_list_covers_older_subagent_calls_and_the_bound_caps_inferred_ones() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(
        10,
        AgentEvent::TurnStopped {
            background_subagents: Some(AgentSubagentIds::default()),
            message: None,
        },
    ));
    assert_eq!(
        registry.apply(report(9, tool_finished("call-1", Some("survey")))),
        AgentReportOutcome::Ignored
    );
    for index in 0..=crate::agents::AGENT_SUBAGENTS_MAX {
        let name = format!("helper-{index}");
        registry.apply(report(11, tool_finished("call-2", Some(&name))));
    }
    assert_eq!(
        status(&mut registry).live_subagents,
        u32::try_from(crate::agents::AGENT_SUBAGENTS_MAX).unwrap()
    );
}
