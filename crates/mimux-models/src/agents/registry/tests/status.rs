//! What an agent's status shows: the main thread's and subagents' calls, running subagents, turn
//! endings, its harness, and status line measurements.

use super::*;

#[test]
fn the_main_threads_running_call_and_answer_follow_its_hooks_outside_the_revision() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    let revision = registry.agents[&thread("main")].revision();
    registry.apply(report(2, AgentEvent::AnswerStarted));
    assert!(status(&mut registry).answering);
    registry.apply(report(3, tool_started("call-1", "Read", None)));
    registry.apply(report(4, tool_started("call-2", "Bash", None)));
    let working = status(&mut registry);
    assert!(!working.answering);
    assert_eq!(working.running_tool.unwrap().as_ref(), "Bash");
    registry.apply(report(5, tool_finished("call-2", None)));
    assert_eq!(status(&mut registry).running_tool.unwrap().as_ref(), "Read");
    registry.apply(report(6, tool_finished("call-1", None)));
    registry.apply(report(7, AgentEvent::AnswerStarted));
    let answering = status(&mut registry);
    assert_eq!(answering.running_tool, None);
    assert!(answering.answering);
    assert_eq!(answering.activity_revision, revision);
    registry.apply(report(8, AgentEvent::AnswerFinished));
    assert!(!status(&mut registry).answering);
    registry.apply(report(9, AgentEvent::AnswerStarted));
    registry.apply(report(10, stopped()));
    let done = status(&mut registry);
    assert!(!done.answering);
    assert_eq!(
        done.activity,
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
}

#[test]
fn a_subagents_calls_show_as_the_step_without_moving_the_main_thread() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("call-1", "Agent", None)));
    registry.apply(report(3, tool_started("sub-1", "Grep", Some("explorer"))));
    let delegating = status(&mut registry);
    assert_eq!(delegating.step.unwrap().tool.as_ref(), "Grep");
    assert_eq!(delegating.running_tool.unwrap().as_ref(), "Agent");
    registry.apply(report(4, tool_finished("sub-1", Some("explorer"))));
    assert_eq!(
        status(&mut registry).running_tool.unwrap().as_ref(),
        "Agent"
    );
    registry.apply(report(5, stopped()));
    assert_eq!(
        registry.apply(report(6, tool_started("sub-2", "Read", Some("explorer")))),
        AgentReportOutcome::Unchanged
    );
    assert_eq!(
        registry.apply(report(7, tool_finished("sub-2", Some("explorer")))),
        AgentReportOutcome::Unchanged
    );
    let done = status(&mut registry);
    assert_eq!(done.step, None);
    assert_eq!(
        done.activity,
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
}

#[test]
fn subagents_count_while_running_and_each_stopped_turn_lists_the_rest() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, AgentEvent::SubagentStarted(untyped("a"))));
    registry.apply(report(3, AgentEvent::SubagentStarted(untyped("b"))));
    // A stop that arrives before its start keeps the subagent stopped.
    registry.apply(report(5, AgentEvent::SubagentStopped(subagent("c"))));
    registry.apply(report(4, AgentEvent::SubagentStarted(untyped("c"))));
    assert_eq!(status(&mut registry).live_subagents, 2);
    // A turn whose subagents still work has not finished for its owner yet.
    assert_eq!(
        registry.apply(report(
            6,
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::from_ids([subagent("b")])),
                message: None,
            },
        )),
        AgentReportOutcome::Changed
    );
    assert_eq!(status(&mut registry).live_subagents, 1);
    // A start older than the stopped turn's list is covered by it.
    registry.apply(report(5, AgentEvent::SubagentStarted(untyped("d"))));
    assert_eq!(status(&mut registry).live_subagents, 1);
    assert_eq!(
        registry.apply(report(7, AgentEvent::SubagentStopped(subagent("b")))),
        AgentReportOutcome::Changed
    );
    assert_eq!(status(&mut registry).live_subagents, 0);
}

#[test]
fn turns_end_answered_or_aborted_and_idle_keeps_the_ending() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, stopped()));
    assert_eq!(
        registry.apply(report(3, AgentEvent::Idle)),
        AgentReportOutcome::Unchanged
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
    registry.apply(report(4, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report(5, AgentEvent::Idle)),
        AgentReportOutcome::Changed
    );
    assert_eq!(
        activity(&registry),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted))
    );
}

#[test]
fn an_agent_shows_the_harness_its_reports_name() {
    let mut registry = AgentRegistry::default();
    registry.apply(codex(report(1, AgentEvent::PromptSubmitted)));
    assert_eq!(status(&mut registry).thread.harness, AgentHarness::Codex);
}

#[test]
fn the_status_line_measures_the_cache_tokens_and_title_and_keeps_unmeasured_context() {
    let mut registry = AgentRegistry::default();
    registry.apply(AgentReport {
        claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
        ..report(1, AgentEvent::PromptSubmitted)
    });
    let cache = AgentPromptCache {
        ttl: AgentCacheTtl::OneHour,
        expires_at: AgentTime::from_unix_micros(3_600_000_000),
    };
    registry.apply(report(
        3,
        AgentEvent::StatusMeasured(AgentStatusLine {
            context: AgentContextUse::try_new(40).ok(),
            context_tokens: Some(AgentContextTokens::new(150_000)),
            prompt_cache: Some(cache),
            session_name: Some(text("Plan the raised bed")),
        }),
    ));
    let measured = status(&mut registry);
    assert_eq!(measured.title.unwrap().as_ref(), "Plan the raised bed");
    assert_eq!(measured.prompt_cache, Some(cache));
    assert_eq!(
        measured.context_tokens,
        Some(AgentContextTokens::new(150_000))
    );
    assert_eq!(
        measured.claude_home.unwrap().as_ref(),
        "/home/ana/.claude-work"
    );
    registry.apply(report(
        4,
        AgentEvent::StatusMeasured(AgentStatusLine {
            session_name: Some(text("orchard")),
            ..AgentStatusLine::default()
        }),
    ));
    let renamed = status(&mut registry);
    assert_eq!(renamed.title.unwrap().as_ref(), "orchard");
    assert_eq!(renamed.prompt_cache, None);
    assert_eq!(renamed.context.map(AgentContextUse::percent), Some(40));
}

#[test]
fn a_calls_late_end_still_retires_it() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    registry.apply(report(2, tool_started("call-1", "Read", None)));
    registry.apply(report(3, tool_started("call-2", "Grep", None)));
    registry.apply(report(5, tool_finished("call-2", None)));
    assert_eq!(
        registry.apply(report(4, tool_finished("call-1", None))),
        AgentReportOutcome::Changed
    );
    assert_eq!(status(&mut registry).running_tool, None);
    assert_eq!(
        registry.apply(report(4, tool_finished("call-1", None))),
        AgentReportOutcome::Ignored
    );
}

#[test]
fn a_background_subagents_permission_returns_its_done_parent_to_done() {
    let answered = AgentActivity::Done(Some(AgentTurnEnding::Answered));
    let waiting_after_turn = || {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, stopped()));
        registry.apply(report(3, tool_started("sub-1", "Bash", Some("explorer"))));
        assert_eq!(
            registry.apply(report(
                4,
                AgentEvent::PermissionRequested(step("Bash", "sub-1"))
            )),
            AgentReportOutcome::RaisesAttention
        );
        registry
    };

    let mut finished = waiting_after_turn();
    finished.apply(report(5, tool_finished("sub-1", Some("explorer"))));
    assert_eq!(activity(&finished), answered);

    for answer in [AgentAnswer::AllowOnce, AgentAnswer::Deny] {
        let mut registry = waiting_after_turn();
        let revision = registry.agents[&thread("main")].revision();
        registry.record_answer(
            &thread("main"),
            revision,
            &answer,
            AgentTime::from_unix_micros(5),
        );
        assert_eq!(activity(&registry), answered, "{answer:?}");
    }
}

#[test]
fn a_request_that_registers_an_agent_resumes_its_turn() {
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, tool_started("call-1", "Bash", None)));
    registry.apply(report(
        2,
        AgentEvent::PermissionRequested(step("Bash", "call-1")),
    ));
    registry.apply(report(3, tool_finished("call-1", None)));
    assert_eq!(activity(&registry), AgentActivity::Working);

    let mut registered = AgentRegistry::default();
    registered.apply(report(
        1,
        AgentEvent::PermissionRequested(step("Bash", "call-1")),
    ));
    registered.apply(report(2, tool_finished("call-1", None)));
    assert_eq!(activity(&registered), AgentActivity::Working);
}

#[test]
fn detected_turn_questions_show_while_the_agent_rests_at_that_turns_end() {
    let questions = AgentTurnQuestions::try_new(vec![AgentTurnQuestion::Confirmation(text(
        "Should I start on step 1?",
    ))])
    .unwrap();
    let mut registry = AgentRegistry::default();
    registry.apply(report(1, AgentEvent::PromptSubmitted));
    assert_eq!(registry.answered_turn(&thread("main")), None);
    registry.apply(report(2, stopped()));
    let answered = registry.answered_turn(&thread("main")).unwrap();
    assert!(registry.set_turn_questions(&thread("main"), answered, questions.clone()));
    assert!(!registry.set_turn_questions(&thread("main"), answered, questions.clone()));
    assert_eq!(
        status(&mut registry).turn_questions,
        Some(questions.clone())
    );

    registry.apply(report(3, AgentEvent::PromptSubmitted));
    assert_eq!(status(&mut registry).turn_questions, None);
    assert!(
        !registry.set_turn_questions(&thread("main"), answered, questions),
        "a detection that finishes after the agent moved on is dropped"
    );
    assert_eq!(status(&mut registry).turn_questions, None);
}
