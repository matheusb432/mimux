//! The threads clients list beside the live agents, own and replicated: kept in memory and
//! reread after each commit or merge, when a peer's replication changes, and when a thread
//! settles with the passing of time; and the reviews and pages of closed threads clients ask for.

use std::time::Duration;

use mimux_application::{
    agents::{
        get_agent_thread_history::{self, GetAgentThreadHistory},
        list_closed_agent_threads::{self, ListClosedAgentThreads},
        review_agent_thread::{
            self, AgentThreadReviewChoice, ReviewAgentThread, ReviewAgentThreadError,
        },
    },
    terminal::delete_terminal_session::SessionAgentThreads,
};
use mimux_models::{
    RemoteHost, SessionName,
    agents::{
        AgentClosedThreadsCursor, AgentClosedThreadsPage, AgentHostName, AgentHostSync,
        AgentThreadHistory, AgentThreadKey, AgentThreadPeers, AgentThreadSearch,
        AgentThreadVersion, AgentTime,
    },
};
use tokio::sync::watch;

use super::{AgentMonitor, now};

/// Waits this long before rereading a history whose read failed.
const HISTORY_RETRY_DELAY: Duration = Duration::from_secs(30);
/// Rereads the history at least this often, so a changed clock cannot leave a thread unsettled
/// for long.
const HISTORY_REREAD_INTERVAL_MAX: Duration = Duration::from_hours(1);

/// How long from `now` until `at`, the instant a thread counts as closed, has passed.
fn until(now: AgentTime, at: AgentTime) -> Duration {
    let micros = at.unix_micros().saturating_sub(now.unix_micros());
    Duration::from_micros(u64::try_from(micros).unwrap_or(0)) + Duration::from_millis(1)
}

impl AgentMonitor {
    /// The threads clients list beside the live agents, as they change.
    pub(crate) fn subscribe_history(&self) -> watch::Receiver<AgentThreadHistory> {
        self.0.history.subscribe()
    }

    /// This machine among the hosts that share threads, while it keeps them.
    pub(crate) fn host(&self) -> Option<&AgentHostName> {
        self.0.writer.as_ref().map(|writer| &writer.host)
    }

    /// Reconnects every observer now, skipping their retry waits.
    pub(crate) fn request_sync(&self) {
        self.0.sync_requests.send_replace(());
    }

    pub(super) fn peers(&self, host: &AgentHostName) -> AgentThreadPeers {
        AgentThreadPeers {
            host: host.clone(),
            peers: self
                .lock()
                .peer_syncs
                .iter()
                .map(|(peer, sync)| (peer.clone().into(), sync.clone()))
                .collect(),
        }
    }

    /// Records how this host replicates `host`, which marks its threads stale or current, and
    /// returns whether that changed.
    pub(super) fn record_peer_sync(&self, host: &RemoteHost, sync: AgentHostSync) -> bool {
        let changed = {
            let mut state = self.lock();
            state
                .peer_syncs
                .iter_mut()
                .find(|(peer, _)| peer == host)
                .is_some_and(|(_, held)| {
                    let changed = *held != sync;
                    *held = sync;
                    changed
                })
        };
        if changed {
            self.0.history_stale.notify_one();
        }
        changed
    }

    /// Keeps the history current until dropped.
    pub(super) async fn refresh_history(&self) {
        let Some(writer) = &self.0.writer else {
            return std::future::pending().await;
        };
        let mut committed = writer.committed();
        loop {
            committed.borrow_and_update();
            let now = now();
            let read = get_agent_thread_history::execute(
                GetAgentThreadHistory {
                    peers: self.peers(&writer.host),
                    now,
                },
                &writer.db,
            )
            .await;
            let wait = match read {
                Ok(read) => {
                    self.publish_history(read.history);
                    read.next_change_at
                        .map_or(HISTORY_REREAD_INTERVAL_MAX, |at| until(now, at))
                        .min(HISTORY_REREAD_INTERVAL_MAX)
                }
                Err(error) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "reading the agent thread history failed"
                    );
                    HISTORY_RETRY_DELAY
                }
            };
            tokio::select! {
                Ok(()) = committed.changed() => {}
                () = self.0.history_stale.notified() => {}
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    fn publish_history(&self, read: AgentThreadHistory) {
        self.0.history.send_if_modified(|history| {
            let changed = *history != read;
            if changed {
                *history = read;
            }
            changed
        });
    }

    /// Writes this host's review of `thread`, this machine's or another host's, at the version
    /// it holds now.
    pub(crate) async fn review_thread(
        &self,
        thread: AgentThreadKey,
        choice: AgentThreadReviewChoice,
    ) -> Result<(), ReviewAgentThreadError> {
        let live_version = self.lock().registry.version_of(&thread);
        self.review_thread_at(thread, choice, live_version).await
    }

    /// Writes this host's review of `thread` at `live_version`, or at the version its stored
    /// row holds when the registry holds none.
    async fn review_thread_at(
        &self,
        thread: AgentThreadKey,
        choice: AgentThreadReviewChoice,
        live_version: Option<AgentThreadVersion>,
    ) -> Result<(), ReviewAgentThreadError> {
        let Some(writer) = &self.0.writer else {
            return Err(ReviewAgentThreadError::NotFound);
        };
        let reviewed = review_agent_thread::execute(
            ReviewAgentThread {
                host: writer.host.clone(),
                key: thread,
                choice,
                live_version,
                decided_at: now(),
            },
            &writer.db,
        )
        .await?;
        if let Some(sync_rev) = reviewed.sync_rev {
            writer.publish_committed(sync_rev);
        }
        Ok(())
    }

    /// A page of the closed threads `search` finds after `after`, at most `limit`.
    pub(crate) async fn closed_threads(
        &self,
        search: Option<AgentThreadSearch>,
        after: Option<AgentClosedThreadsCursor>,
        limit: usize,
    ) -> anyhow::Result<AgentClosedThreadsPage> {
        let Some(writer) = &self.0.writer else {
            return Ok(AgentClosedThreadsPage {
                threads: Vec::new(),
                next: None,
            });
        };
        list_closed_agent_threads::execute(
            ListClosedAgentThreads {
                peers: self.peers(&writer.host),
                search,
                after,
                limit,
                now: now(),
            },
            &writer.db,
        )
        .await
    }
}

impl SessionAgentThreads for AgentMonitor {
    fn idle_threads(&self, session: &SessionName) -> Vec<(AgentThreadKey, AgentThreadVersion)> {
        self.lock().registry.idle_threads_in(session)
    }

    async fn close_threads(
        &self,
        threads: Vec<(AgentThreadKey, AgentThreadVersion)>,
    ) -> anyhow::Result<()> {
        if self.0.writer.is_none() {
            return Ok(());
        }
        for (thread, version) in threads {
            self.review_thread_at(thread, AgentThreadReviewChoice::Close, Some(version))
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settling_instant_is_waited_for_just_past_it_and_a_past_one_at_once() {
        let at = |micros| AgentTime::from_unix_micros(micros);
        assert_eq!(
            until(at(1_000), at(3_000)),
            Duration::from_micros(2_000) + Duration::from_millis(1)
        );
        assert_eq!(until(at(3_000), at(1_000)), Duration::from_millis(1));
    }
}
