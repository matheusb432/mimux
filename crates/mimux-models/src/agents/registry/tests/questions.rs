//! Question dialogs whose reports arrive out of order, since a script's calls and its subagents
//! report at once, and the queue Claude Code shows a script's concurrent questions in.

use super::*;

fn asked(call: Option<&str>) -> AgentEvent {
    asking(questions(), call)
}

fn asking(questions: AgentQuestions, call: Option<&str>) -> AgentEvent {
    AgentEvent::QuestionsAsked {
        questions,
        tool_use: call.and_then(tool_use),
    }
}

fn sizes() -> AgentQuestions {
    AgentQuestions::try_new(vec![
        AgentQuestion::try_new(None, text("Which size?"), false, vec![text("S"), text("L")])
            .unwrap(),
    ])
    .unwrap()
}

fn waiting_on(registry: &AgentRegistry) -> Option<(AgentQuestions, Option<AgentToolUseId>)> {
    let record = &registry.agents[&thread("main")];
    match &record.activity {
        AgentActivity::Waiting(AgentPending::Questions(questions)) => {
            Some((questions.clone(), record.awaited_tool_use.clone()))
        }
        _ => None,
    }
}

#[test]
fn a_question_asked_late_still_waits_while_its_call_runs() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(3, tool_started("sub-1", "Bash", Some("worker"))));
    assert_eq!(
        registry.apply(report(2, asked(Some("ask")))),
        AgentReportOutcome::RaisesAttention
    );
    registry.apply(report(4, tool_finished("sub-1", Some("worker"))));
    assert_eq!(
        registry.apply(report(5, asked(None))),
        AgentReportOutcome::Unchanged
    );
    registry.apply(report(6, tool_finished("sub-2", Some("worker"))));
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    registry.apply(report(7, tool_finished("ask", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_permission_requests_questions_wait_on_the_call_asking_them() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("script", "REPL", None)));
    // The script's question and its background agent start at once, and the question's own
    // start arrives last.
    registry.apply(report(4, tool_started("agent", "Agent", None)));
    registry.apply(report(5, asked(None)));
    registry.apply(report(6, tool_finished("agent", None)));
    assert_eq!(waiting_on(&registry), Some((questions(), None)));
    assert_eq!(
        registry.apply(report(3, asked(Some("ask")))),
        AgentReportOutcome::Ignored
    );
    registry.apply(report(7, tool_finished("sub-1", Some("worker"))));
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    registry.apply(report(8, tool_finished("ask", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn only_an_unknown_main_thread_call_ends_questions_asked_by_no_known_call() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("read", "Read", None)));
    registry.apply(report(3, asked(None)));
    registry.apply(report(4, tool_finished("sub-1", Some("worker"))));
    registry.apply(report(5, tool_finished("read", None)));
    assert_eq!(waiting_on(&registry), Some((questions(), None)));
    registry.apply(report(6, tool_finished("ask", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_late_end_of_the_awaited_call_answers_its_questions() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("ask"))));
    registry.apply(report(5, tool_started("sub-1", "Bash", Some("worker"))));
    assert_eq!(
        registry.apply(report(4, tool_finished("ask", None))),
        AgentReportOutcome::Changed
    );
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_late_question_waits_on_nothing_once_its_call_or_turn_is_over() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(3, tool_finished("ask", None)));
    assert_eq!(
        registry.apply(report(2, asked(Some("ask")))),
        AgentReportOutcome::Ignored
    );
    assert_eq!(activity(&registry), AgentActivity::Working);

    registry.apply(report(5, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report(4, asked(Some("before")))),
        AgentReportOutcome::Ignored
    );
    assert_eq!(activity(&registry), AgentActivity::Working);

    registry.apply(report(7, stopped()));
    assert_eq!(
        registry.apply(report(6, asked(Some("stopped")))),
        AgentReportOutcome::Ignored
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
}

#[test]
fn queued_dialogs_wait_in_the_order_asked_whatever_order_their_reports_arrive_in() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(3, asking(sizes(), Some("second"))));
    registry.apply(report(2, asked(Some("first"))));
    registry.apply(report(4, asked(None)));
    registry.apply(report(5, asking(sizes(), None)));
    assert_eq!(
        waiting_on(&registry),
        Some((questions(), tool_use("first")))
    );
    assert_eq!(
        registry.apply(report(6, tool_finished("first", None))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(waiting_on(&registry), Some((sizes(), tool_use("second"))));
    registry.apply(report(7, tool_finished("second", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn the_next_call_asking_the_same_questions_is_a_new_dialog() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("first"))));
    // The first dialog's end arrives after the next one's start and permission request.
    registry.apply(report(4, asked(Some("second"))));
    registry.apply(report(5, asked(None)));
    let revision = registry.agents[&thread("main")].revision;
    assert_eq!(
        registry.apply(report(3, tool_finished("first", None))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(
        waiting_on(&registry),
        Some((questions(), tool_use("second")))
    );
    assert_eq!(registry.agents[&thread("main")].revision, revision.next());
    registry.apply(report(6, tool_finished("second", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn questions_asked_behind_another_request_wait_once_it_is_answered() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("sub-bash", "Bash", Some("worker"))));
    registry.apply(report(
        3,
        AgentEvent::PermissionRequested(step("Bash", "b")),
    ));
    registry.apply(report(5, tool_started("sub-read", "Read", Some("reader"))));
    assert_eq!(
        registry.apply(report(4, asked(Some("ask")))),
        AgentReportOutcome::Ignored
    );
    assert_eq!(
        registry.apply(report(6, tool_finished("sub-bash", Some("worker")))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    registry.apply(report(7, tool_finished("ask", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_question_a_script_asks_after_its_turn_ended_waits_then_leaves_it_done() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, stopped()));
    registry.apply(report(4, tool_started("sub-1", "Bash", Some("worker"))));
    assert_eq!(
        registry.apply(report(3, asked(Some("ask")))),
        AgentReportOutcome::RaisesAttention
    );
    registry.apply(report(5, tool_finished("ask", None)));
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
}

#[test]
fn a_script_stopped_by_a_dismissed_dialog_aborts_its_turn() {
    let interrupted = |call: &str| AgentEvent::ToolFinished {
        tool_use: tool_use(call),
        interrupted: true,
        subagent: None,
    };
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("script", "REPL", None)));
    registry.apply(report(3, asked(Some("ask"))));
    registry.apply(report(4, asked(None)));
    registry.apply(report(5, interrupted("script")));
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted))
    );

    registry.apply(report(6, AgentEvent::PromptSubmitted));
    registry.apply(report(7, tool_started("script-2", "REPL", None)));
    registry.apply(report(8, asked(Some("ask-2"))));
    registry.apply(report(10, tool_finished("sub-1", Some("worker"))));
    registry.apply(report(9, interrupted("script-2")));
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted))
    );
    registry.apply(report(12, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report(11, interrupted("script-2"))),
        AgentReportOutcome::Ignored
    );
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn allowing_a_permission_from_mimux_shows_the_question_queued_behind_it() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("sub-bash", "Bash", Some("worker"))));
    registry.apply(report(
        3,
        AgentEvent::PermissionRequested(step("Bash", "b")),
    ));
    let permission = registry.agents[&thread("main")].revision;
    assert_eq!(
        registry.apply(report(4, asked(Some("ask")))),
        AgentReportOutcome::Unchanged
    );
    registry.record_answer(
        &thread("main"),
        permission,
        &crate::agents::AgentAnswer::AllowOnce,
        at(5),
    );
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    registry.apply(report(6, tool_finished("sub-bash", Some("worker"))));
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
}

#[test]
fn a_late_end_of_a_call_not_known_to_run_answers_questions_asked_by_no_known_call() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("script", "REPL", None)));
    registry.apply(report(4, asked(None)));
    registry.apply(report(10, tool_finished("sub-1", Some("worker"))));
    registry.apply(report(9, tool_finished("ask", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
    assert_eq!(
        registry.apply(report(3, asked(Some("ask")))),
        AgentReportOutcome::Ignored
    );
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_question_reported_after_its_end_stays_answered_however_many_calls_ended_since() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(3, tool_finished("ask", None)));
    for call in 0..40 {
        let id = format!("read-{call}");
        registry.apply(report(10 + 2 * call, tool_started(&id, "Read", None)));
        registry.apply(report(11 + 2 * call, tool_finished(&id, None)));
    }
    assert_eq!(
        registry.apply(report(2, asked(Some("ask")))),
        AgentReportOutcome::Ignored
    );

    registry.apply(report(100, stopped()));
    registry.apply(report(102, tool_finished("after", None)));
    assert_eq!(
        registry.apply(report(101, asked(Some("after")))),
        AgentReportOutcome::Ignored
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
}

#[test]
fn a_question_asked_before_its_turn_ended_stays_closed_after_another_request() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("script", "REPL", None)));
    registry.apply(report(
        4,
        AgentEvent::ToolFinished {
            tool_use: tool_use("script"),
            interrupted: true,
            subagent: None,
        },
    ));
    assert_eq!(
        registry.apply(report(3, asked(Some("dismissed")))),
        AgentReportOutcome::Ignored
    );
    registry.apply(report(5, tool_started("sub-bash", "Bash", Some("worker"))));
    registry.apply(report(
        6,
        AgentEvent::PermissionRequested(step("Bash", "b")),
    ));
    registry.apply(report(7, tool_finished("sub-bash", Some("worker"))));
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted))
    );
}

#[test]
fn a_permission_requested_while_a_question_waits_queues_behind_it() {
    let write = step("Write", "notes.txt");
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("script", "REPL", None)));
    registry.apply(report(3, asked(Some("ask"))));
    registry.apply(report(4, tool_started("write", "Write", None)));
    registry.apply(report(5, asked(None)));
    assert_eq!(
        registry.apply(report(6, AgentEvent::PermissionRequested(write.clone()))),
        AgentReportOutcome::Unchanged
    );
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    assert_eq!(
        registry.apply(report(7, tool_finished("ask", None))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
    registry.apply(report(8, tool_finished("write", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_permission_queues_behind_questions_whose_call_has_not_reported() {
    let write = step("Write", "notes.txt");
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("script", "REPL", None)));
    registry.apply(report(3, asked(None)));
    registry.apply(report(4, AgentEvent::PermissionRequested(write.clone())));
    assert_eq!(waiting_on(&registry), Some((questions(), None)));
    registry.apply(report(5, tool_finished("ask", None)));
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
}

#[test]
fn queued_permissions_and_questions_wait_in_the_order_they_were_asked() {
    let write = step("Write", "notes.txt");
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("first"))));
    registry.apply(report(3, AgentEvent::PermissionRequested(write.clone())));
    registry.apply(report(4, asking(sizes(), Some("second"))));
    registry.apply(report(5, tool_finished("first", None)));
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
    let permission = registry.agents[&thread("main")].revision;
    registry.record_answer(
        &thread("main"),
        permission,
        &crate::agents::AgentAnswer::AllowOnce,
        at(6),
    );
    assert_eq!(waiting_on(&registry), Some((sizes(), tool_use("second"))));
}

fn screen(lines: &[&str]) -> crate::agents::AgentDialogScreen {
    crate::agents::AgentDialogScreen::from_pane_text(&lines.join("\n"))
}

fn asking_screen(question: &str) -> crate::agents::AgentDialogScreen {
    screen(&[
        "● Planting",
        "──────────",
        &format!("  │ {question}"),
        "  ❯ 1. Red",
    ])
}

fn permission_screen() -> crate::agents::AgentDialogScreen {
    screen(&[
        "──────────",
        " Do you want to proceed?",
        " ❯ 1. Yes",
        "   2. No",
    ])
}

fn confirm(
    registry: &mut AgentRegistry,
    screen: &crate::agents::AgentDialogScreen,
) -> Result<(), crate::agents::AgentAnswerError> {
    let revision = registry.agents[&thread("main")].revision;
    registry.confirm_dialog_shown(&thread("main"), revision, screen, at(100))
}

#[test]
fn an_answer_to_a_dialog_the_screen_shows_goes_ahead() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("ask"))));
    let revision = registry.agents[&thread("main")].revision;
    assert_eq!(confirm(&mut registry, &asking_screen("Which?")), Ok(()));
    assert_eq!(registry.agents[&thread("main")].revision, revision);
    assert_eq!(
        registry.confirm_dialog_shown(
            &thread("main"),
            revision.next(),
            &asking_screen("Which?"),
            at(100)
        ),
        Err(crate::agents::AgentAnswerError::Stale)
    );
}

#[test]
fn questions_the_screen_shows_before_those_reported_first_take_the_wait() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    // The second call's report was stamped first.
    registry.apply(report(2, asking(sizes(), Some("second"))));
    registry.apply(report(3, asked(Some("first"))));
    assert_eq!(waiting_on(&registry), Some((sizes(), tool_use("second"))));
    let revision = registry.agents[&thread("main")].revision;

    assert_eq!(
        confirm(&mut registry, &asking_screen("Which?")),
        Err(crate::agents::AgentAnswerError::NotShown)
    );
    assert_eq!(
        waiting_on(&registry),
        Some((questions(), tool_use("first")))
    );
    assert!(registry.agents[&thread("main")].revision > revision);
    assert_eq!(confirm(&mut registry, &asking_screen("Which?")), Ok(()));
    registry.apply(report(4, tool_finished("first", None)));
    assert_eq!(waiting_on(&registry), Some((sizes(), tool_use("second"))));
}

#[test]
fn a_permission_answer_waits_on_the_question_dialog_the_screen_shows_instead() {
    let bash = step("Bash", "b");
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, AgentEvent::PermissionRequested(bash.clone())));
    registry.apply(report(3, asked(Some("ask"))));
    assert_eq!(
        confirm(&mut registry, &asking_screen("Which?")),
        Err(crate::agents::AgentAnswerError::NotShown)
    );
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    registry.apply(report(4, tool_finished("ask", None)));
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(bash))
    );
}

#[test]
fn a_question_answer_waits_on_the_permission_dialog_the_screen_shows_instead() {
    let write = step("Write", "notes.txt");
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("ask"))));
    registry.apply(report(3, AgentEvent::PermissionRequested(write.clone())));
    assert_eq!(
        confirm(&mut registry, &permission_screen()),
        Err(crate::agents::AgentAnswerError::NotShown)
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
    let permission = registry.agents[&thread("main")].revision;
    registry.record_answer(
        &thread("main"),
        permission,
        &crate::agents::AgentAnswer::AllowOnce,
        at(101),
    );
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
}

#[test]
fn an_answer_to_a_dialog_the_screen_does_not_show_is_refused_when_no_known_request_shows() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("ask"))));
    let revision = registry.agents[&thread("main")].revision;
    for shown in [
        asking_screen("Which size?"),
        permission_screen(),
        screen(&["$ "]),
    ] {
        assert_eq!(
            confirm(&mut registry, &shown),
            Err(crate::agents::AgentAnswerError::NotShown)
        );
        assert_eq!(registry.agents[&thread("main")].revision, revision);
    }
}

#[test]
fn a_late_permission_queues_once_and_survives_an_unrelated_call_ending() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("ask"))));
    registry.apply(report(3, tool_started("write", "Write", None)));
    registry.apply(report(5, tool_started("other", "Read", Some("worker"))));
    registry.apply(report(6, tool_finished("other", Some("worker"))));
    let write = step("Write", "notes.txt");
    let permission = report(4, AgentEvent::PermissionRequested(write.clone()));
    registry.apply(permission.clone());
    registry.apply(permission);
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    assert_eq!(
        registry.apply(report(7, tool_finished("ask", None))),
        AgentReportOutcome::RaisesAttention
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Waiting(AgentPending::Permission(write))
    );
    let revision = registry.agents[&thread("main")].revision;
    registry.record_answer(&thread("main"), revision, &AgentAnswer::AllowOnce, at(8));
    assert_eq!(activity(&registry), AgentActivity::Working);
}

#[test]
fn a_late_completion_removes_the_queued_permission_that_waited_on_it() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, asked(Some("ask"))));
    registry.apply(report(3, tool_started("write", "Write", None)));
    registry.apply(report(6, AgentEvent::AnswerFinished));
    registry.apply(report(
        4,
        AgentEvent::PermissionRequested(step("Write", "file")),
    ));
    registry.apply(report(5, tool_finished("write", None)));
    assert_eq!(waiting_on(&registry), Some((questions(), tool_use("ask"))));
    registry.apply(report(7, tool_finished("ask", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);
}
