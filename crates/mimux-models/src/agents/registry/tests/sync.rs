//! Which transitions dirty a thread for replication, how ended threads drain and revive across
//! epochs, other hosts' claims, and the live bound.

use super::*;

#[test]
fn only_durable_transitions_dirty_a_thread_and_measurements_ride_along() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    assert_eq!(registry.take_dirty(&host()).len(), 1);

    registry.apply(report(2, tool_started("call-1", "Bash", None)));
    registry.apply(report(3, AgentEvent::AnswerStarted));
    registry.apply(report(4, tool_finished("call-1", None)));
    registry.apply(report(
        5,
        AgentEvent::StatusMeasured(AgentStatusLine {
            context: AgentContextUse::try_new(40).ok(),
            context_tokens: Some(AgentContextTokens::new(150_000)),
            prompt_cache: Some(AgentPromptCache {
                ttl: AgentCacheTtl::FiveMinutes,
                expires_at: at(300),
            }),
            session_name: None,
        }),
    ));
    assert_eq!(registry.take_dirty(&host()), []);

    let durable = [
        AgentEvent::StatusMeasured(AgentStatusLine {
            session_name: Some(text("orchard")),
            ..AgentStatusLine::default()
        }),
        AgentEvent::SubagentStarted(untyped("survey")),
        AgentEvent::PermissionRequested(step("Bash", "rm")),
    ];
    for (at, event) in (6..).zip(durable) {
        registry.apply(report(at, event.clone()));
        let drained = registry.take_dirty(&host());
        assert_eq!(drained.len(), 1, "{event:?}");
        assert_eq!(drained[0].context, AgentContextUse::try_new(40).ok());
    }
    let revision = registry.agents[&thread("main")].revision();
    registry.record_answer(&thread("main"), revision, &AgentAnswer::AllowOnce, at(9));
    assert_eq!(registry.take_dirty(&host()).len(), 1);
    observe(&mut registry, &[(1, "orchard", "claude")]);
    assert_eq!(
        registry.take_dirty(&host())[0]
            .session
            .as_ref()
            .unwrap()
            .as_ref(),
        "orchard"
    );
    observe(&mut registry, &[(1, "orchard", "claude")]);
    assert_eq!(registry.take_dirty(&host()), []);
}

#[test]
fn a_session_end_ends_the_thread_for_the_drain_instead_of_forgetting_it() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, AgentEvent::SubagentStarted(untyped("survey"))));
    assert_eq!(
        registry.apply(report(
            3,
            AgentEvent::SessionEnded(AgentSessionEndReason::Clear)
        )),
        AgentReportOutcome::Changed
    );
    assert!(registry.is_empty());
    assert_eq!(registry.statuses().as_slice(), []);
    assert!(!registry.contains(&thread("main")));
    assert!(registry.knows(&thread("main")));
    // Nothing but activity after its end takes it up again.
    assert_eq!(
        registry.apply(report(2, AgentEvent::PromptSubmitted)),
        AgentReportOutcome::Ignored
    );
    assert_eq!(
        registry.apply(report(4, AgentEvent::Idle)),
        AgentReportOutcome::Ignored
    );

    let drained = registry.take_dirty(&host());
    assert_eq!(drained.len(), 1);
    assert_eq!(
        drained[0].ended,
        Some(AgentThreadEnd {
            at: at(3),
            reason: AgentThreadEndReason::Clear,
        })
    );
    assert_eq!(drained[0].subagents.live(), []);
    assert!(!registry.knows(&thread("main")));
}

#[test]
fn a_registration_and_a_revival_mint_epochs_no_lower_than_the_second_they_happen_in() {
    let second = |seconds: i64| at(seconds * 1_000_000);
    let mut registry = AgentRegistry::default();
    let now = second(1_700_000_000);
    registry.apply_adopting(report(1, started()), AgentThreadAdoption::Fresh, now);
    let registered = registry.take_dirty(&host()).remove(0).version.owner_epoch;
    assert_eq!(registered, AgentOwnerEpoch::new(1_700_000_000));

    registry.apply(report(2, ended()));
    registry.apply_adopting(
        report(3, started()),
        AgentThreadAdoption::Fresh,
        second(1_600_000_000),
    );
    let revived = registry.take_dirty(&host()).remove(0).version.owner_epoch;
    assert_eq!(revived, AgentOwnerEpoch::new(1_700_000_001));
}

#[test]
fn activity_after_an_undrained_end_revives_the_thread_one_epoch_on() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, ended()));
    assert_eq!(
        registry.apply(report_in("main", 3, 4, started())),
        AgentReportOutcome::Changed
    );
    let drained = registry.take_dirty(&host());
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].ended, None);
    assert_eq!(drained[0].version.owner_epoch, AgentOwnerEpoch::new(2));
    assert_eq!(drained[0].pane, TerminalPaneId::new(3));
    assert_eq!(drained[0].first_seen_at, at(1));
}

#[test]
fn a_claimed_row_is_held_at_the_reports_pane_and_takes_its_non_registering_hooks() {
    let mut registry = AgentRegistry::default();
    let prompt = report_in("main", 1, 20, AgentEvent::PromptSubmitted);
    let adoption =
        AgentThreadAdoption::decide(Some(stored_thread("gus")), &host(), &prompt, at(20));
    assert_eq!(
        registry.apply_adopting(prompt, adoption, at(20)),
        AgentReportOutcome::Changed
    );
    let drained = registry.take_dirty(&host());
    assert_eq!(drained[0].owner, host());
    assert_eq!(drained[0].version.owner_epoch, AgentOwnerEpoch::new(3));
    assert_eq!(drained[0].pane, TerminalPaneId::new(1));
    assert_eq!(drained[0].session, None);

    let mut restored = AgentRegistry::default();
    let stop = report_in(
        "main",
        4,
        7,
        AgentEvent::SubagentStopped(subagent("survey")),
    );
    let adoption = AgentThreadAdoption::decide(Some(stored_thread("tower")), &host(), &stop, at(7));
    assert_eq!(
        restored.apply_adopting(stop, adoption, at(7)),
        AgentReportOutcome::Changed
    );
    assert_eq!(restored.take_dirty(&host())[0].subagents.live(), []);
    // A thread the registry holds takes its reports whatever a stale row decided.
    assert_ne!(
        restored.apply_adopting(
            report_in("main", 4, 8, AgentEvent::Idle),
            AgentThreadAdoption::Refused,
            at(8),
        ),
        AgentReportOutcome::Ignored
    );
    assert_eq!(
        AgentRegistry::default().apply_adopting(
            report(30, started()),
            AgentThreadAdoption::Refused,
            at(30)
        ),
        AgentReportOutcome::Ignored
    );
}

#[test]
fn a_thread_leaves_only_for_another_hosts_claim_that_outranks_its_epoch() {
    let mut registry = AgentRegistry::default();
    assert!(registry.restore(stored_thread("tower")));
    let gus = AgentHostName::try_new("gus".to_owned()).unwrap();
    let claim = |owner: &AgentHostName, epoch| AgentThreadOwnership {
        owner: owner.clone(),
        epoch: AgentOwnerEpoch::new(epoch),
    };
    // At the held epoch the higher host name keeps it, and this host's own row never claims
    // it away.
    assert!(!registry.yield_to(&thread("main"), &claim(&gus, 2), &host()));
    assert!(!registry.yield_to(&thread("main"), &claim(&host(), 9), &host()));
    assert_eq!(
        registry.version_of(&thread("main")).map(|v| v.owner_epoch),
        Some(AgentOwnerEpoch::new(2))
    );

    assert!(registry.yield_to(&thread("main"), &claim(&gus, 3), &host()));
    assert!(!registry.knows(&thread("main")));
    assert_eq!(registry.version_of(&thread("main")), None);
    assert_eq!(registry.take_dirty(&host()), []);
}

#[test]
fn ended_threads_free_their_place_under_the_live_bound() {
    let mut registry = AgentRegistry::default();
    for pane in 0..u32::try_from(AGENTS_MAX).unwrap() {
        let name = format!("agent-{pane}");
        registry.apply(report_in(&name, pane, 1, started()));
    }
    registry.apply(report_in("agent-0", 0, 2, ended()));
    assert_eq!(
        registry.apply(report_in("extra", 9999, 3, started())),
        AgentReportOutcome::Changed
    );
}
