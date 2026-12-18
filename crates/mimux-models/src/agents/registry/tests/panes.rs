//! Which conversation holds each pane, how panes name sessions and expire agents, the agent bound,
//! and linked tasks.

use super::*;

#[test]
fn a_new_conversation_takes_over_its_pane_unless_it_is_older() {
    let mut registry = AgentRegistry::default();
    registry.apply(report_in("old", 1, 5, AgentEvent::PromptSubmitted));
    assert_eq!(
        registry.apply(report_in("stale", 1, 4, started())),
        AgentReportOutcome::Ignored
    );
    registry.apply(report_in("new", 1, 6, started()));
    let conversations: Vec<_> = registry
        .agents
        .keys()
        .map(|thread| thread.conversation.as_ref())
        .collect();
    assert_eq!(conversations, ["new"]);
    let replaced = AgentThreadEnd {
        at: at(6),
        reason: AgentThreadEndReason::Replaced,
    };
    assert_eq!(drained_ends(&mut registry), [("old".to_owned(), replaced)]);

    // `/clear` starts the next conversation in the pane, whose start may come first.
    registry.apply(report_in(
        "cleared",
        1,
        7,
        AgentEvent::SessionStarted(AgentSessionStartSource::Clear),
    ));
    let cleared = AgentThreadEnd {
        at: at(7),
        reason: AgentThreadEndReason::Clear,
    };
    assert_eq!(drained_ends(&mut registry), [("new".to_owned(), cleared)]);
}

#[test]
fn the_agent_bound_rejects_new_conversations() {
    let mut registry = AgentRegistry::default();
    for pane in 0..u32::try_from(AGENTS_MAX).unwrap() {
        let name = format!("agent-{pane}");
        registry.apply(report_in(&name, pane, 1, started()));
    }
    assert_eq!(
        registry.apply(report_in("extra", 9999, 1, started())),
        AgentReportOutcome::Ignored
    );
}

#[test]
fn panes_name_sessions_and_expire_agents_that_left_them() {
    let mut registry = AgentRegistry::default();
    registry.apply(report_in("closed", 1, 1, started()));
    registry.apply(report_in("exited", 2, 1, started()));
    registry.apply(report_in("shim", 3, 1, started()));
    assert_eq!(registry.statuses().as_slice(), []);
    assert!(observe(
        &mut registry,
        &[
            (1, "work", "claude"),
            (2, "work-1", "claude"),
            (3, "notes", "sh")
        ]
    ));
    assert_eq!(registry.statuses().as_slice().len(), 3);
    assert!(observe(
        &mut registry,
        &[(2, "work-1", "zsh"), (3, "notes", "sh")]
    ));
    let sessions: Vec<_> = registry
        .statuses()
        .as_slice()
        .iter()
        .map(|agent| agent.session.to_string())
        .collect();
    assert_eq!(sessions, ["notes"]);
    assert!(!observe(&mut registry, &[(3, "notes", "sh")]));
    let end = |reason| AgentThreadEnd {
        at: at(1000),
        reason,
    };
    assert_eq!(
        drained_ends(&mut registry),
        [
            ("closed".to_owned(), end(AgentThreadEndReason::PaneClosed)),
            (
                "exited".to_owned(),
                end(AgentThreadEndReason::ShellReturned)
            ),
        ]
    );
}

#[test]
fn a_shell_observed_during_startup_does_not_hide_the_agents_later_exit() {
    let mut registry = AgentRegistry::default();
    registry.apply(codex(report(1, AgentEvent::PromptSubmitted)));
    observe(&mut registry, &[(1, "orchard", "sh")]);
    observe(&mut registry, &[(1, "orchard", "codex")]);
    assert_eq!(registry.statuses().as_slice().len(), 1);

    assert!(observe(&mut registry, &[(1, "orchard", "sh")]));
    assert_eq!(registry.statuses().as_slice(), []);
}

#[test]
fn statuses_name_linked_tasks_with_their_resolved_summaries() {
    let mut registry = AgentRegistry::default();
    let id = AgentTaskId::try_new("MUX-0290".to_owned()).unwrap();
    let mut started = report(1, started());
    started.tasks = AgentTaskIds::try_new(vec![id.clone()]).unwrap();
    registry.apply(started);
    observe(&mut registry, &[(1, "mimux", "claude")]);
    let summary = AgentTaskSummary {
        title: text("agents: report state"),
        status: text("active"),
    };
    assert!(registry.set_task_summary(id.clone(), Some(summary.clone())));
    assert!(!registry.set_task_summary(id.clone(), Some(summary.clone())));
    let other = AgentTaskId::try_new("MUX-1".to_owned()).unwrap();
    assert!(!registry.set_task_summary(other, Some(summary.clone())));
    assert_eq!(
        registry.statuses().as_slice()[0].tasks,
        [AgentTask {
            id,
            summary: Some(summary)
        }]
    );
}

#[test]
fn codex_can_keep_working_while_waiting_for_an_answer() {
    let mut registry = AgentRegistry::default();
    registry.apply(codex(report(1, AgentEvent::PromptSubmitted)));
    let mut pane = AgentPaneObservation {
        pane: TerminalPaneId::new(1),
        session: SessionName::try_new("work".to_owned()).unwrap(),
        foreground: TerminalForeground::from_process_name("codex"),
        codex_action_required: true,
    };
    let mut alerts = Vec::new();
    assert!(
        registry.observe_panes_with_attention(std::slice::from_ref(&pane), at(2), |key| alerts
            .push(key.clone()))
    );
    let waiting = registry.statuses();
    assert!(matches!(
        waiting.as_slice()[0].activity,
        AgentActivity::Waiting(AgentPending::Input(_))
    ));
    registry.apply(codex(report(3, tool_started("call", "Bash", None))));
    registry.apply(codex(report(4, tool_finished("call", None))));
    assert!(
        !registry.observe_panes_with_attention(std::slice::from_ref(&pane), at(5), |key| alerts
            .push(key.clone()))
    );
    assert_eq!(alerts, [waiting.as_slice()[0].thread.clone()]);
    assert_eq!(
        registry.statuses().as_slice()[0].activity,
        waiting.as_slice()[0].activity
    );
    pane.codex_action_required = false;
    assert!(registry.observe_panes(&[pane], at(6)));
    assert_eq!(
        registry.statuses().as_slice()[0].activity,
        AgentActivity::Working
    );
}
