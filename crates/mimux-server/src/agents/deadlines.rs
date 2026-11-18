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
