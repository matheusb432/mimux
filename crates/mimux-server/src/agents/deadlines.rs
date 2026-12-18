//! Continues failed turns once their wait ends and flags agents that went silent, as the
//! registry's deadlines come due.

use std::time::Duration;

use mimux_application::agents::answer_agent::{self, AnswerAgent};
use mimux_models::agents::{AgentAnswer, AgentContinue, AgentTime};

use super::{AgentMonitor, now};

/// Bounds a wait between deadline checks, so a clock that jumps holds no deadline back for long.
const DEADLINE_WAIT_MAX: Duration = Duration::from_mins(1);

fn wait_until(deadline: AgentTime, now: AgentTime) -> Duration {
    let micros = deadline.unix_micros().saturating_sub(now.unix_micros());
    Duration::from_micros(u64::try_from(micros).unwrap_or(0))
}

impl AgentMonitor {
    /// Acts on each deadline of the registry as it comes due, until cancelled.
    pub(super) async fn follow_deadlines(&self) {
        loop {
            let deadline = self.lock().registry.next_deadline();
            let wait = deadline
                .map_or(DEADLINE_WAIT_MAX, |deadline| wait_until(deadline, now()))
                .min(DEADLINE_WAIT_MAX);
            tokio::select! {
                () = self.0.deadlines_stale.notified() => continue,
                () = tokio::time::sleep(wait) => {}
            }
            for due in self.take_due(now()) {
                self.continue_turn(due).await;
            }
        }
    }

    /// Flags the agents that went silent by `at`, raising their attention, and takes the continues
    /// due by then.
    fn take_due(&self, at: AgentTime) -> Vec<AgentContinue> {
        let mut state = self.lock();
        let silenced = state.registry.mark_silences(at);
        if !silenced.is_empty() {
            self.publish(&state);
        }
        for thread in &silenced {
            tracing::info!(conversation = %thread.conversation, "an agent went silent");
            if !self.raise_attention(&state, thread) {
                state.attention_pending.insert(thread.clone());
            }
        }
        state.registry.take_due_continues(at)
    }

    /// Types a continue into a failed turn, as its owner's retry does. A continue that cannot
    /// reach a turn still failed at the same revision leaves it to its owner.
    async fn continue_turn(&self, due: AgentContinue) {
        let AgentContinue {
            thread,
            revision,
            attempt,
        } = due;
        let _admission = self.admit_answer().await;
        let result = answer_agent::execute(
            AnswerAgent {
                host: None,
                thread: thread.clone(),
                revision,
                answer: AgentAnswer::Retry,
            },
            self.0.remote_hosts.configured(),
            self,
            &self.terminal(),
            &self.0.remote_hosts.client,
        )
        .await;
        match result {
            Ok(()) => {
                tracing::info!(conversation = %thread.conversation, attempt, "continued a failed turn");
            }
            Err(error) => {
                tracing::warn!(
                    conversation = %thread.conversation,
                    attempt,
                    %error,
                    "continuing a failed turn did not happen"
                );
                let mut state = self.lock();
                if state.registry.abandon_continue(&thread, revision) {
                    self.publish(&state);
                }
                let still_failed = state
                    .registry
                    .version_of(&thread)
                    .is_some_and(|version| version.activity_revision == revision);
                if still_failed && !self.raise_attention(&state, &thread) {
                    state.attention_pending.insert(thread);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_infra::agent_processes::AgentHomes;
    use mimux_models::{
        SessionName,
        agents::{
            AgentConversationId, AgentEvent, AgentFailure, AgentHarness, AgentPaneObservation,
            AgentReport, AgentTaskIds, AgentText, AgentThreadAdoption, AgentThreadKey,
        },
        terminal_activity::{TerminalForeground, TerminalPaneId},
    };

    use super::*;
    use crate::remote_hosts::RemoteHosts;

    #[tokio::test]
    async fn a_continue_that_cannot_be_typed_stops_reading_as_a_retry_and_raises_attention_once() {
        let (attention, mut raised) = tokio::sync::mpsc::channel(8);
        let monitor = AgentMonitor::new(
            None,
            RemoteHosts::new(Vec::new(), mimux_infra::ssh::SshRemoteHosts::default()),
            crate::tasks_module::ModuleTaskTracker::default(),
            Some(attention),
            None,
            AgentHomes::default(),
            None,
        );
        let report = |at, event| {
            let report = AgentReport {
                thread: AgentThreadKey {
                    harness: AgentHarness::ClaudeCode,
                    conversation: AgentConversationId::try_new("orchard".to_owned()).unwrap(),
                },
                pane: TerminalPaneId::new(1),
                observed_at: AgentTime::from_unix_micros(at),
                tasks: AgentTaskIds::default(),
                claude_home: None,
                working_directory: None,
                event,
            };
            monitor.apply_report(report, AgentThreadAdoption::Fresh);
        };
        report(1, AgentEvent::PromptSubmitted);
        monitor.lock().registry.observe_panes(
            &[AgentPaneObservation {
                pane: TerminalPaneId::new(1),
                session: SessionName::try_new("orchard".to_owned()).unwrap(),
                foreground: TerminalForeground::from_process_name("claude"),
                codex_action_required: false,
            }],
            AgentTime::from_unix_micros(2),
        );
        report(
            3,
            AgentEvent::TurnFailed(AgentFailure {
                kind: AgentText::from_text("server_error").unwrap(),
                message: AgentText::from_text("API Error: Connection error."),
            }),
        );
        let local = monitor.subscribe_local();
        assert!(local.borrow().as_slice()[0].retrying);
        assert!(raised.try_recv().is_err(), "a retried failure");

        for due in monitor.take_due(now()) {
            monitor.continue_turn(due).await;
        }
        assert!(!local.borrow().as_slice()[0].retrying);
        assert!(raised.try_recv().is_ok());
        assert!(raised.try_recv().is_err());
    }
}
