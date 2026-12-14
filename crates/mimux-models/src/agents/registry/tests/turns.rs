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

#[test]
fn a_late_stop_closes_the_wait_once_without_rewinding_the_thread() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("script", "REPL", None)));
    registry.apply(report(
        3,
        AgentEvent::QuestionsAsked {
            questions: questions(),
            tool_use: tool_use("ask"),
        },
    ));
    registry.apply(report(6, AgentEvent::AnswerFinished));
    registry.take_dirty(&host());

    assert_eq!(
        registry.apply(report_in("main", 2, 4, stopped())),
        AgentReportOutcome::RaisesAttention
    );
    let finished = registry.take_dirty(&host()).pop().unwrap();
    assert_eq!(
        finished.activity,
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
    assert_eq!(finished.pane, TerminalPaneId::new(1));
    assert_eq!(finished.reported_at, at(6));
    assert_eq!(finished.activity_changed_at, at(4));
    assert_eq!(
        registry.apply(report(4, stopped())),
        AgentReportOutcome::Ignored
    );
    assert_eq!(registry.take_dirty(&host()), []);
    let done = status(&mut registry);
    assert_eq!(done.running_tool, None);
    assert_eq!(done.step, None);
}

#[test]
fn a_late_turn_end_clears_even_a_later_stamped_wait_but_leaves_a_new_turn_alone() {
    for (end, ending) in [
        (stopped(), AgentTurnEnding::Answered),
        (AgentEvent::Idle, AgentTurnEnding::Aborted),
    ] {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(4, AgentEvent::InputRequested(text("waiting"))));
        registry.apply(report(3, end.clone()));
        let done = status(&mut registry);
        assert_eq!(done.activity, AgentActivity::Done(Some(ending)));
        assert_eq!(done.activity_changed_at, at(4));

        registry.apply(report(5, AgentEvent::CodeOutputDelivered));
        registry.apply(report(6, tool_started("build", "Bash", None)));
        assert_eq!(registry.apply(report(3, end)), AgentReportOutcome::Ignored);
        assert_eq!(activity(&registry), AgentActivity::Working);
    }
}

#[test]
fn late_reports_from_an_earlier_turn_leave_a_new_request_alone() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(5, AgentEvent::PromptSubmitted));
    let write = step("Write", "notes.txt");
    registry.apply(report(6, AgentEvent::PermissionRequested(write.clone())));
    for event in [
        AgentEvent::PermissionRequested(step("Read", "old")),
        stopped(),
        AgentEvent::Idle,
    ] {
        assert_eq!(
            registry.apply(report(2, event)),
            AgentReportOutcome::Ignored
        );
    }
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
}

#[test]
fn a_late_permission_waits_on_the_call_that_started_before_it() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("write", "Write", None)));
    registry.apply(report(4, tool_started("other", "Write", Some("worker"))));
    let write = step("Write", "notes.txt");
    let permission = report(3, AgentEvent::PermissionRequested(write.clone()));
    assert_eq!(
        registry.apply(permission.clone()),
        AgentReportOutcome::RaisesAttention
    );
    registry.apply(report(5, tool_finished("other", Some("worker"))));
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
    registry.apply(report(7, AgentEvent::AnswerFinished));
    assert_eq!(
        registry.apply(report(6, tool_finished("write", None))),
        AgentReportOutcome::Changed
    );
    assert_eq!(activity(&registry), AgentActivity::Working);
    assert_eq!(registry.apply(permission), AgentReportOutcome::Ignored);
}

#[test]
fn a_late_permission_stays_closed_after_its_call_or_turn_ended() {
    for end in [
        tool_finished("write", None),
        stopped(),
        AgentEvent::PromptSubmitted,
    ] {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, tool_started("write", "Write", None)));
        registry.apply(report(4, end));
        let before = activity(&registry);
        assert_eq!(
            registry.apply(report(
                3,
                AgentEvent::PermissionRequested(step("Write", "file"))
            )),
            AgentReportOutcome::Ignored
        );
        assert_eq!(activity(&registry), before);
    }
}

#[test]
fn an_answered_permission_is_not_reopened_by_a_replay() {
    for (answer, expected) in [
        (AgentAnswer::AllowOnce, AgentActivity::Working),
        (
            AgentAnswer::Deny,
            AgentActivity::Done(Some(AgentTurnEnding::Aborted)),
        ),
    ] {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        let permission = report(2, AgentEvent::PermissionRequested(step("Read", "notes")));
        registry.apply(permission.clone());
        let revision = registry.agents[&thread("main")].revision;
        registry.record_answer(&thread("main"), revision, &answer, at(3));
        assert!(!registry.apply(permission.clone()).changed());
        registry.apply(report(4, AgentEvent::AnswerFinished));
        assert_eq!(registry.apply(permission), AgentReportOutcome::Ignored);
        assert_eq!(activity(&registry), expected);
    }
}

#[test]
fn a_permission_without_a_start_survives_a_different_tools_completion() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(3, tool_started("read", "Read", Some("worker"))));
    registry.apply(report(4, tool_finished("read", Some("worker"))));
    let request = report(2, AgentEvent::PermissionRequested(step("Write", "file")));
    assert_eq!(
        registry.apply(request.clone()),
        AgentReportOutcome::RaisesAttention
    );
    registry.apply(report(5, tool_finished("write", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
    assert_eq!(registry.apply(request), AgentReportOutcome::Ignored);
}
