//! A turn's progress through its calls, permission requests, and endings, and the order of late
//! reports and measurements.

use super::*;

#[test]
fn a_code_mode_script_keeps_the_line_through_its_wait_and_its_calls_until_the_next_script() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, started()));
    registry.apply(report(2, AgentEvent::PromptSubmitted));
    let shown = |registry: &AgentRegistry| registry.agents[&thread("main")].step.clone();
    let wait = AgentStep {
        tool: AgentToolName::from_text("Poll").unwrap(),
        summary: None,
    };
    registry.apply(report(3, tool_started("wait-1", "Poll", None)));
    assert_eq!(
        shown(&registry).map(|step| step.tool),
        Some(wait.tool.clone())
    );
    let survey = step("REPL", "Survey the readers");
    for (at, event) in [
        (
            4,
            AgentEvent::ToolStarted {
                step: survey.clone(),
                tool_use: tool_use("script-1"),
                subagent: None,
            },
        ),
        (5, tool_started("wait-2", "Poll", None)),
        (6, tool_started("inner-1", "Bash", None)),
        (7, tool_started("inner-2", "mcp__mimux__agent_find", None)),
    ] {
        registry.apply(report(at, event));
        assert_eq!(shown(&registry), Some(survey.clone()));
    }
    let build = step("REPL", "Build the client");
    registry.apply(report(
        8,
        AgentEvent::ToolStarted {
            step: build.clone(),
            tool_use: tool_use("script-2"),
            subagent: None,
        },
    ));
    assert_eq!(shown(&registry), Some(build));
    let read = step("Read", "src/main.rs");
    registry.apply(report(9, stopped()));
    registry.apply(report(10, AgentEvent::PromptSubmitted));
    registry.apply(report(
        11,
        AgentEvent::ToolStarted {
            step: read.clone(),
            tool_use: tool_use("read-1"),
            subagent: None,
        },
    ));
    registry.apply(report(12, tool_started("wait-3", "Poll", None)));
    assert_eq!(shown(&registry), Some(read));
}

#[test]
fn a_turn_works_waits_on_permission_and_finishes() {
    let mut registry = AgentRegistry::default();
    assert_eq!(
        registry.apply(report(1, started())),
        AgentReportOutcome::Changed
    );
    assert_eq!(activity(&registry), AgentActivity::Done(None));
    assert_eq!(
        registry.apply(report(2, AgentEvent::PromptSubmitted)),
        AgentReportOutcome::Changed
    );
    let write = step("Write", "hello.txt");
    registry.apply(report(
        3,
        AgentEvent::ToolStarted {
            step: write.clone(),
            tool_use: tool_use("call-1"),
            subagent: None,
        },
    ));
    assert_eq!(
        registry.apply(report(4, AgentEvent::PermissionRequested(write.clone()))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(
        registry.apply(report(
            5,
            AgentEvent::InputRequested(text("needs permission"))
        )),
        AgentReportOutcome::Unchanged
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
    registry.apply(report(
        6,
        AgentEvent::ToolFinished {
            tool_use: tool_use("call-1"),
            interrupted: false,
            subagent: None,
        },
    ));
    assert_eq!(activity(&registry), AgentActivity::Working);
    assert_eq!(
        registry.apply(report(7, stopped())),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
    let agent = &registry.agents[&thread("main")];
    assert_eq!(agent.turn_started_at, Some(AgentTime::from_unix_micros(2)));
    assert_eq!(agent.step, None);
    assert_eq!(agent.revision.get(), 4);
}

#[test]
fn another_calls_end_leaves_a_pending_request_waiting() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(
        2,
        AgentEvent::QuestionsAsked {
            questions: questions(),
            tool_use: tool_use("question"),
        },
    ));
    let finished = |at, id| {
        report(
            at,
            AgentEvent::ToolFinished {
                tool_use: tool_use(id),
                interrupted: false,
                subagent: None,
            },
        )
    };
    assert_eq!(
        registry.apply(finished(3, "subagent-call")),
        AgentReportOutcome::Unchanged
    );
    assert!(matches!(activity(&registry), AgentActivity::Waiting(_)));
    registry.apply(finished(4, "question"));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_permission_never_waits_on_a_finished_call() {
    let mut registry = AgentRegistry::default();
    let started = |at, id| {
        report(
            at,
            AgentEvent::ToolStarted {
                step: step("Bash", id),
                tool_use: tool_use(id),
                subagent: None,
            },
        )
    };
    let finished = |at, id| {
        report(
            at,
            AgentEvent::ToolFinished {
                tool_use: tool_use(id),
                interrupted: false,
                subagent: None,
            },
        )
    };
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(started(2, "first"));
    registry.apply(finished(3, "first"));
    // The second call's start arrives after its permission request and is too old to apply.
    registry.apply(report(
        5,
        AgentEvent::PermissionRequested(step("Bash", "b")),
    ));
    assert_eq!(
        registry.apply(started(4, "second")),
        AgentReportOutcome::Ignored
    );
    registry.apply(finished(6, "second"));
    assert_eq!(activity(&registry), AgentActivity::Working);

    // A call denied in the terminal reports no end before the next prompt.
    registry.apply(started(7, "denied"));
    registry.apply(report(
        8,
        AgentEvent::PermissionRequested(step("Bash", "d")),
    ));
    registry.apply(report(9, AgentEvent::PromptSubmitted));
    registry.apply(report(
        11,
        AgentEvent::PermissionRequested(step("Bash", "e")),
    ));
    assert_eq!(
        registry.apply(started(10, "third")),
        AgentReportOutcome::Ignored
    );
    registry.apply(finished(12, "third"));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn idle_and_interrupts_end_turns_that_never_stopped_but_keep_failures() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(
        2,
        AgentEvent::PermissionRequested(step("Write", "a")),
    ));
    registry.apply(report(3, AgentEvent::Idle));
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted))
    );

    registry.apply(report(4, AgentEvent::PromptSubmitted));
    registry.apply(report(
        5,
        AgentEvent::ToolFinished {
            tool_use: None,
            interrupted: true,
            subagent: None,
        },
    ));
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted))
    );

    let failure = AgentFailure {
        kind: text("billing_error"),
        message: AgentText::from_text("Credit balance is too low"),
    };
    registry.apply(report(6, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report(7, AgentEvent::TurnFailed(failure.clone()))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(
        registry.apply(report(8, AgentEvent::Idle)),
        AgentReportOutcome::Unchanged
    );
    assert_eq!(activity(&registry), AgentActivity::Errored(failure));
}

#[test]
fn late_reports_and_unregistering_events_are_ignored() {
    let mut registry = AgentRegistry::default();
    assert_eq!(
        registry.apply(report(1, AgentEvent::Idle)),
        AgentReportOutcome::Ignored
    );
    let context = AgentContextUse::try_new(40).unwrap();
    assert_eq!(
        registry.apply(report(1, measured(context))),
        AgentReportOutcome::Ignored
    );
    assert!(registry.is_empty());
    registry.apply(report(5, stopped()));
    assert_eq!(
        registry.apply(report(4, AgentEvent::PromptSubmitted)),
        AgentReportOutcome::Ignored
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
    assert_eq!(
        registry.apply(report(6, measured(context))),
        AgentReportOutcome::Changed
    );
    assert_eq!(
        registry.apply(report(7, ended())),
        AgentReportOutcome::Changed
    );
    assert!(registry.is_empty());
}

#[test]
fn context_measurements_keep_their_own_order() {
    let mut registry = AgentRegistry::default();
    let context = |percent| measured(AgentContextUse::try_new(percent).unwrap());
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report(5, context(30))),
        AgentReportOutcome::Changed
    );
    assert_eq!(
        registry.apply(report(
            4,
            AgentEvent::PermissionRequested(step("Write", "a"))
        )),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(
        registry.apply(report(3, context(20))),
        AgentReportOutcome::Ignored
    );
    let record = &registry.agents[&thread("main")];
    assert_eq!(
        record.status_line.context.map(AgentContextUse::percent),
        Some(30)
    );
}

#[test]
fn a_late_tool_completion_keeps_an_ended_codex_turn_finished() {
    let failure = AgentFailure {
        kind: text("unavailable"),
        message: AgentText::from_text("Service unavailable"),
    };
    for (ending, expected) in [
        (
            stopped(),
            AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        ),
        (
            AgentEvent::Idle,
            AgentActivity::Done(Some(AgentTurnEnding::Aborted)),
        ),
        (
            AgentEvent::TurnFailed(failure.clone()),
            AgentActivity::Errored(failure),
        ),
    ] {
        let codex_report = |at, event| codex(report(at, event));
        let mut registry = AgentRegistry::default();
        registry.apply(codex_report(1, AgentEvent::PromptSubmitted));
        registry.apply(codex_report(2, tool_started("call-1", "Bash", None)));
        registry.apply(codex_report(3, ending));

        assert_eq!(
            registry.apply(codex_report(4, tool_finished("call-1", None))),
            AgentReportOutcome::Unchanged
        );
        let done = status(&mut registry);
        assert_eq!(done.activity, expected);
        assert_eq!(done.step, None);
        assert_eq!(done.running_tool, None);
        assert_eq!(done.thread.harness, AgentHarness::Codex);
    }
}

#[test]
fn code_output_starts_a_turn_only_when_idle() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    let build = step("Bash", "just test");
    registry.apply(report(
        2,
        AgentEvent::ToolStarted {
            step: build.clone(),
            tool_use: tool_use("call-1"),
            subagent: None,
        },
    ));
    assert_eq!(
        registry.apply(report(3, AgentEvent::CodeOutputDelivered)),
        AgentReportOutcome::Unchanged
    );
    let agent = &registry.agents[&thread("main")];
    assert_eq!(agent.turn_started_at, Some(AgentTime::from_unix_micros(1)));
    assert_eq!(agent.step, Some(build));

    registry.apply(report(4, stopped()));
    assert_eq!(
        registry.apply(report(5, AgentEvent::CodeOutputDelivered)),
        AgentReportOutcome::Changed
    );
    assert_eq!(activity(&registry), AgentActivity::Working);
    assert_eq!(
        registry.agents[&thread("main")].turn_started_at,
        Some(AgentTime::from_unix_micros(5))
    );
}
