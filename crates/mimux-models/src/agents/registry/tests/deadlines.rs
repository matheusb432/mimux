//! Continues of turns that failed on their own, and agents that go silent.

use super::*;
use crate::agents::{AGENT_SILENCE_AFTER, AGENT_TURN_CONTINUES_MAX, AgentContinue};

const SECOND: i64 = 1_000_000;

fn failed(kind: &str, message: Option<&str>) -> AgentEvent {
    AgentEvent::TurnFailed(AgentFailure {
        kind: text(kind),
        message: message.map(text),
    })
}

fn lost_connection() -> AgentEvent {
    failed("server_error", Some("API Error: Connection error."))
}

/// Takes the continues due at `micros`, as the attempts they make.
fn due(registry: &mut AgentRegistry, micros: i64) -> Vec<u8> {
    registry
        .take_due_continues(at(micros))
        .into_iter()
        .map(|AgentContinue { attempt, .. }| attempt)
        .collect()
}

#[test]
fn a_transient_failure_waits_for_a_continue_instead_of_raising_attention() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report(2 * SECOND, lost_connection())),
        AgentReportOutcome::Changed
    );
    assert_eq!(registry.next_deadline(), Some(at(17 * SECOND)));
    assert_eq!(due(&mut registry, 16 * SECOND), Vec::<u8>::new());
    let revision = registry.agents[&thread("main")].revision();
    assert_eq!(
        registry.take_due_continues(at(17 * SECOND)),
        [AgentContinue {
            thread: thread("main"),
            revision,
            attempt: 1,
        }]
    );
    assert_eq!(due(&mut registry, 100 * SECOND), Vec::<u8>::new());
}

#[test]
fn a_failed_turn_reads_as_retrying_until_its_continue_starts_it_again() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(2 * SECOND, lost_connection()));
    assert!(status(&mut registry).retrying);
    due(&mut registry, 17 * SECOND);
    assert!(status(&mut registry).retrying);
    registry.apply(report(18 * SECOND, AgentEvent::PromptSubmitted));
    assert!(!status(&mut registry).retrying);
}

#[test]
fn a_turn_no_continue_will_retry_does_not_read_as_retrying() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(2 * SECOND, failed("billing_error", None)));
    assert!(!status(&mut registry).retrying);
}

#[test]
fn an_abandoned_continue_stops_the_retry_of_the_turn_it_names() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(2 * SECOND, lost_connection()));
    due(&mut registry, 17 * SECOND);
    let failed = registry.agents[&thread("main")].revision();
    registry.apply(report(18 * SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(19 * SECOND, lost_connection()));
    assert!(!registry.abandon_continue(&thread("main"), failed));
    assert!(status(&mut registry).retrying);

    let failed = registry.agents[&thread("main")].revision();
    assert!(!registry.abandon_continue(&thread("main"), failed));
    assert!(
        status(&mut registry).retrying,
        "its continue is not typed yet"
    );
    due(&mut registry, 100 * SECOND);
    assert!(registry.abandon_continue(&thread("main"), failed));
    assert!(!status(&mut registry).retrying);
}

#[test]
fn abandoning_a_continue_moves_neither_its_turn_nor_the_next_deadline() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(2 * SECOND, lost_connection()));
    due(&mut registry, 17 * SECOND);
    let failed = registry.agents[&thread("main")].revision();
    registry.apply(report(18 * SECOND, lost_connection()));
    let deadline = registry.next_deadline();
    assert!(deadline.is_some());
    let before = status(&mut registry);
    registry.abandon_continue(&thread("main"), failed);
    assert_eq!(registry.next_deadline(), deadline);
    assert_eq!(status(&mut registry), before);
}

#[test]
fn continues_wait_longer_each_time_and_stop_at_the_cap_with_attention() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    let mut clock = SECOND;
    for attempt in 1..=AGENT_TURN_CONTINUES_MAX {
        clock += SECOND;
        assert_eq!(
            registry.apply(report(clock, lost_connection())),
            AgentReportOutcome::Changed
        );
        clock = registry.next_deadline().unwrap().unix_micros();
        assert_eq!(due(&mut registry, clock), [attempt]);
        // The continue's prompt starts the turn again without counting as the owner's.
        clock += SECOND;
        registry.apply(report(clock, AgentEvent::PromptSubmitted));
    }
    assert_eq!(
        registry.apply(report(clock + SECOND, lost_connection())),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(registry.next_deadline(), None);
}

#[test]
fn the_owners_prompt_or_a_finished_turn_restores_every_continue() {
    for restart in [AgentEvent::PromptSubmitted, stopped()] {
        let mut registry = AgentRegistry::default();
        registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
        for attempt in 0..AGENT_TURN_CONTINUES_MAX {
            let failed_at = (i64::from(attempt) * 3 + 2) * 1_000 * SECOND;
            registry.apply(report(failed_at, lost_connection()));
            due(&mut registry, failed_at + 999 * SECOND);
            registry.apply(report(
                failed_at + 1_000 * SECOND,
                AgentEvent::PromptSubmitted,
            ));
        }
        registry.apply(report(90_000 * SECOND, restart.clone()));
        registry.apply(report(90_001 * SECOND, AgentEvent::PromptSubmitted));
        assert_eq!(
            registry.apply(report(90_002 * SECOND, lost_connection())),
            AgentReportOutcome::Changed
        );
    }
}

#[test]
fn an_answer_or_a_new_turn_cancels_a_pending_continue() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(2 * SECOND, lost_connection()));
    registry.apply(report(3 * SECOND, AgentEvent::PromptSubmitted));
    assert_eq!(due(&mut registry, 100 * SECOND), Vec::<u8>::new());
}

#[test]
fn failures_that_do_not_pass_on_their_own_and_codex_turns_raise_attention_at_once() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report(
            2 * SECOND,
            failed("rate_limit", Some("You've hit your 5-hour limit"))
        )),
        AgentReportOutcome::RaisesAttention
    );
    let mut registry = AgentRegistry::default();
    registry.apply(codex(report(SECOND, AgentEvent::PromptSubmitted)));
    assert_eq!(
        registry.apply(codex(report(2 * SECOND, lost_connection()))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(registry.next_deadline(), None);
}

/// The conversations that went silent by `micros`.
fn silenced(registry: &mut AgentRegistry, micros: i64) -> Vec<String> {
    registry
        .mark_silences(at(micros))
        .into_iter()
        .map(|thread| thread.conversation.to_string())
        .collect()
}

const NONE: [&str; 0] = [];

fn silence_micros() -> i64 {
    i64::try_from(AGENT_SILENCE_AFTER.as_micros()).unwrap()
}

#[test]
fn an_open_turn_without_reports_goes_silent_once_until_it_reports() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    let deadline = SECOND + silence_micros();
    assert_eq!(registry.next_deadline(), Some(at(deadline)));
    assert_eq!(silenced(&mut registry, deadline - 1), NONE);
    assert_eq!(silenced(&mut registry, deadline), ["main"]);
    assert_eq!(status(&mut registry).silent_since, Some(at(SECOND)));
    assert_eq!(silenced(&mut registry, deadline + SECOND), NONE);
    assert_eq!(
        registry.apply(report(
            deadline + 2 * SECOND,
            measured(AgentContextUse::try_new(5).unwrap())
        )),
        AgentReportOutcome::Changed
    );
    assert!(status(&mut registry).silent_since.is_some());
    // Even a report the turn's order ignores shows the agent alive.
    assert_eq!(
        registry.apply(report(SECOND / 2, AgentEvent::AnswerFinished)),
        AgentReportOutcome::Changed
    );
    assert_eq!(status(&mut registry).silent_since, None);
}

#[test]
fn a_running_call_keeps_a_turn_from_going_silent_unless_it_delegates() {
    let late = 100 * silence_micros();
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(2 * SECOND, tool_started("build", "Bash", None)));
    assert_eq!(registry.next_deadline(), None);
    assert_eq!(silenced(&mut registry, late), NONE);

    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(2 * SECOND, tool_started("delegate", "Agent", None)));
    registry.apply(report(
        3 * SECOND,
        AgentEvent::SubagentStarted(untyped("helper")),
    ));
    registry.apply(report(
        4 * SECOND,
        tool_started("test", "Bash", Some("helper")),
    ));
    assert_eq!(silenced(&mut registry, late), NONE);
    registry.apply(report(late, tool_finished("test", Some("helper"))));
    assert_eq!(silenced(&mut registry, late + silence_micros()), ["main"]);
}

#[test]
fn only_a_turn_that_works_or_delegates_goes_silent() {
    let late = 100 * silence_micros();
    for events in [
        vec![AgentEvent::PromptSubmitted, stopped()],
        vec![AgentEvent::PromptSubmitted, lost_connection()],
        vec![
            AgentEvent::PromptSubmitted,
            AgentEvent::InputRequested(text("Continue?")),
        ],
    ] {
        let mut registry = AgentRegistry::default();
        for (micros, event) in (1..).zip(events) {
            registry.apply(report(micros, event));
        }
        assert_eq!(silenced(&mut registry, late), NONE);
    }
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, AgentEvent::SubagentStarted(untyped("survey"))));
    registry.apply(report(3, stopped()));
    assert_eq!(silenced(&mut registry, late), ["main"]);
}

#[test]
fn a_late_failure_retries_once_and_a_stale_end_cannot_cancel_it() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(SECOND, AgentEvent::PromptSubmitted));
    registry.apply(report(4 * SECOND, AgentEvent::AnswerFinished));
    assert_eq!(
        registry.apply(report(3 * SECOND, lost_connection())),
        AgentReportOutcome::Changed
    );
    assert!(status(&mut registry).retrying);
    assert_eq!(
        registry.apply(report(2 * SECOND, stopped())),
        AgentReportOutcome::Ignored
    );
    assert_eq!(due(&mut registry, 18 * SECOND), [1]);
    assert_eq!(
        registry.apply(report(3 * SECOND, lost_connection())),
        AgentReportOutcome::Ignored
    );
    assert_eq!(due(&mut registry, 100 * SECOND), Vec::<u8>::new());
}
