//! Holds this machine's sleep off while any of its own agents works.

use mimux_application::ports::SleepInhibitor;
use mimux_models::agents::{AgentStatuses, AgentsWorking};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// Follows `agents` until `cancellation` or until their sender closes, keeping one hold whose
/// reason names how many agents work, and dropping it once none do.
pub(crate) async fn follow_agents<I: SleepInhibitor>(
    inhibitor: I,
    mut agents: watch::Receiver<AgentStatuses>,
    cancellation: CancellationToken,
) {
    let mut current: Option<(AgentsWorking, I::Hold)> = None;
    let mut failing = false;
    loop {
        let working = AgentsWorking::from_statuses(&agents.borrow_and_update());
        match working {
            None => {
                if current.take().is_some() {
                    tracing::info!("no agent works, so this machine may sleep again");
                }
            }
            Some(working)
                if current
                    .as_ref()
                    .is_some_and(|(reason, _)| *reason == working) => {}
            Some(working) => match inhibitor.inhibit(working).await {
                Ok(new_hold) => {
                    if current.is_none() {
                        tracing::info!(agents = working.count().get(), "holding sleep off");
                    }
                    // Replacing the earlier hold only after this one exists leaves no gap.
                    current = Some((working, new_hold));
                    failing = false;
                }
                Err(error) => {
                    let error = format!("{:#}", anyhow::Error::from(error));
                    if failing {
                        tracing::debug!(error = %error, "sleep is still not held off");
                    } else {
                        tracing::warn!(error = %error, "could not hold sleep off while agents work");
                    }
                    failing = true;
                }
            },
        }
        tokio::select! {
            () = cancellation.cancelled() => break,
            changed = agents.changed() => if changed.is_err() { break },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    use mimux_application::ports::SleepInhibitorError;
    use mimux_models::{
        SessionName,
        agents::{
            AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentStatus,
            AgentThreadKey, AgentTime,
        },
        terminal_activity::TerminalPaneId,
    };
    use tokio::sync::mpsc;

    use super::*;

    #[derive(Debug, Eq, PartialEq)]
    enum Event {
        Held(String),
        Released(String),
        Failed,
    }

    struct FakeHold {
        reason: String,
        events: mpsc::UnboundedSender<Event>,
    }

    impl Drop for FakeHold {
        fn drop(&mut self) {
            let _ = self
                .events
                .send(Event::Released(std::mem::take(&mut self.reason)));
        }
    }

    struct FakeInhibitor {
        events: mpsc::UnboundedSender<Event>,
        failures_left: AtomicUsize,
    }

    impl SleepInhibitor for FakeInhibitor {
        type Hold = FakeHold;

        fn inhibit(
            &self,
            reason: AgentsWorking,
        ) -> impl Future<Output = Result<FakeHold, SleepInhibitorError>> + Send {
            let fail = self
                .failures_left
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
            let outcome = if fail {
                let _ = self.events.send(Event::Failed);
                Err(SleepInhibitorError(anyhow::anyhow!("no logind")))
            } else {
                let reason = reason.to_string();
                let _ = self.events.send(Event::Held(reason.clone()));
                Ok(FakeHold {
                    reason,
                    events: self.events.clone(),
                })
            };
            std::future::ready(outcome)
        }
    }

    fn agent(name: &str, activity: AgentActivity, revision: u64) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(name.to_owned()).unwrap(),
            },
            session: SessionName::try_new(name.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: AgentActivityRevision::new(revision),
            step: None,
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(0),
            context: None,
            tasks: Vec::new(),
            running_tool: None,
            answering: false,
            live_subagents: 0,
            live_subagent_types: Vec::new(),
            prompt_cache: None,
            context_tokens: None,
            title: None,
            claude_home: None,
            silent_since: None,
            typed_answer: None,
            retrying: false,
            turn_questions: None,
        }
    }

    fn statuses(agents: Vec<AgentStatus>) -> AgentStatuses {
        AgentStatuses::try_new(agents).unwrap()
    }

    struct Follower {
        agents: watch::Sender<AgentStatuses>,
        events: mpsc::UnboundedReceiver<Event>,
        cancellation: CancellationToken,
        task: tokio::task::JoinHandle<()>,
    }

    impl Follower {
        fn start(initial: AgentStatuses, failures: usize) -> Self {
            let (events_sender, events) = mpsc::unbounded_channel();
            let (agents, receiver) = watch::channel(initial);
            let cancellation = CancellationToken::new();
            let inhibitor = FakeInhibitor {
                events: events_sender,
                failures_left: AtomicUsize::new(failures),
            };
            let task = tokio::spawn(follow_agents(inhibitor, receiver, cancellation.clone()));
            Self {
                agents,
                events,
                cancellation,
                task,
            }
        }

        async fn next(&mut self) -> Event {
            tokio::time::timeout(Duration::from_secs(5), self.events.recv())
                .await
                .unwrap()
                .unwrap()
        }

        async fn stop(self) {
            self.cancellation.cancel();
            self.task.await.unwrap();
        }
    }

    fn held(reason: &str) -> Event {
        Event::Held(reason.to_owned())
    }

    fn released(reason: &str) -> Event {
        Event::Released(reason.to_owned())
    }

    #[tokio::test]
    async fn the_hold_follows_the_working_count_and_ends_once_every_agent_rests() {
        let mut follower =
            Follower::start(statuses(vec![agent("a", AgentActivity::Working, 1)]), 0);
        assert_eq!(follower.next().await, held("1 agent working"));

        follower.agents.send_replace(statuses(vec![
            agent("a", AgentActivity::Working, 2),
            agent("b", AgentActivity::Working, 1),
        ]));
        assert_eq!(follower.next().await, held("2 agents working"));
        assert_eq!(follower.next().await, released("1 agent working"));

        follower.agents.send_replace(statuses(vec![
            agent("a", AgentActivity::Done(None), 3),
            agent("b", AgentActivity::Done(None), 2),
        ]));
        assert_eq!(follower.next().await, released("2 agents working"));
        follower.stop().await;
    }

    #[tokio::test]
    async fn stopping_the_server_releases_the_hold() {
        let mut follower =
            Follower::start(statuses(vec![agent("a", AgentActivity::Working, 1)]), 0);
        assert_eq!(follower.next().await, held("1 agent working"));

        follower.cancellation.cancel();

        assert_eq!(follower.next().await, released("1 agent working"));
        follower.task.await.unwrap();
    }

    #[tokio::test]
    async fn a_failed_hold_is_tried_again_on_the_next_agent_change() {
        let mut follower =
            Follower::start(statuses(vec![agent("a", AgentActivity::Working, 1)]), 1);
        assert_eq!(follower.next().await, Event::Failed);

        follower
            .agents
            .send_replace(statuses(vec![agent("a", AgentActivity::Working, 2)]));

        assert_eq!(follower.next().await, held("1 agent working"));
        follower.stop().await;
    }
}
