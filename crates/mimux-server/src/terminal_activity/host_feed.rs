//! Follows a configured host's subscribed sessions through the host's own Mimux, with one
//! `mimux terminal activity watch` per host. Its attention versions advance this machine's
//! workers of those sessions, and its titles name them. While it cannot run, the workers retry
//! until it runs again.

use std::{sync::Arc, time::Duration};

use mimux_application::ports::terminal_activity_client::{
    HostActivityClient, HostActivityWatch as _, HostActivityWatchError, TerminalActivityClient,
    TerminalActivityInspectionError, TerminalOutputEvent, TerminalOutputObserver,
    TerminalPaneInspection,
};
use mimux_models::{
    RemoteHost, SessionName,
    terminal_activity::{
        TerminalActivitySession, TerminalActivitySnapshot, TerminalActivitySubscriptions,
        TerminalAttentionVersion, TerminalSessionActivities, TerminalSessionActivity,
    },
};
use mimux_wire::terminal_activity::{self, TerminalActivityFrameInflater};
use tokio::{
    sync::{Notify, watch},
    task::JoinHandle,
};

use crate::{remote_hosts::RemoteHostTimerDivisor, retry_delay::RetryDelay};

/// Spaces attempts at a host whose stream fails, as its scans are spaced: the first retry after
/// the minimum, doubling up to the maximum.
const RETRY_DELAY_MIN: Duration = Duration::from_secs(2);
const RETRY_DELAY_MAX: Duration = Duration::from_mins(2);
/// Spaces attempts at a host whose Mimux predates activity streams, until an update there.
const UNSUPPORTED_RETRY_DELAY: Duration = Duration::from_mins(10);
/// Bounds how long a stream may take to report anything before it counts as down; the host's
/// Mimux sends its first frame as soon as its server answers.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub(super) enum HostFeedState {
    /// Starting, for the first time or after a stream that ran; observers wait for it.
    Connecting,
    /// The host's own sessions as its latest frame reported them, named as the host names them.
    Running(TerminalSessionActivities),
    /// The latest attempt failed before any frame, so observers fail until the stream runs
    /// again.
    Down,
}

/// One host's stream, which runs while it has sessions to follow and ends when dropped.
pub(super) struct HostFeed {
    subscriptions: watch::Sender<TerminalActivitySubscriptions>,
    state: watch::Receiver<HostFeedState>,
    task: JoinHandle<()>,
}

impl HostFeed {
    /// Each change of the stream's state is announced on `activity_changes`, so the monitor
    /// publishes what the stream reports.
    pub(super) fn start(
        client: Arc<impl HostActivityClient>,
        host: RemoteHost,
        timers: RemoteHostTimerDivisor,
        activity_changes: Arc<Notify>,
    ) -> Self {
        let (subscriptions, subscribed) = watch::channel(TerminalActivitySubscriptions::default());
        let (state_updates, state) = watch::channel(HostFeedState::Connecting);
        let state_updates = StateUpdates {
            state: state_updates,
            activity_changes,
        };
        let task = tokio::spawn(follow(client, host, subscribed, state_updates, timers));
        Self {
            subscriptions,
            state,
            task,
        }
    }

    /// Follows `subscriptions`, which name sessions as the host names them; none ends the
    /// stream.
    pub(super) fn subscribe(&self, subscriptions: TerminalActivitySubscriptions) {
        self.subscriptions.send_if_modified(|current| {
            if *current == subscriptions {
                return false;
            }
            *current = subscriptions;
            true
        });
    }

    /// What the running stream last reported of `session`, which this machine names.
    pub(super) fn activity(
        &self,
        session: &TerminalActivitySession,
    ) -> Option<TerminalSessionActivity> {
        match &*self.state.borrow() {
            HostFeedState::Running(activities) => activities.get(&session.on_its_host()).cloned(),
            HostFeedState::Connecting | HostFeedState::Down => None,
        }
    }

    /// Ends the stream and waits for its task, which ends the host's command.
    pub(super) async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }

    /// The client for the host's session observers.
    pub(super) fn session_client(&self) -> RemoteSessionClient {
        RemoteSessionClient {
            state: self.state.clone(),
            subscriptions: self.subscriptions.subscribe(),
        }
    }
}

impl Drop for HostFeed {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Where a stream's task sets its state, announcing each change to the activity monitor.
struct StateUpdates {
    state: watch::Sender<HostFeedState>,
    activity_changes: Arc<Notify>,
}

impl StateUpdates {
    fn replace(&self, state: HostFeedState) {
        self.state.send_replace(state);
        self.activity_changes.notify_one();
    }

    fn modify(&self, modify: impl FnOnce(&mut HostFeedState) -> bool) {
        if self.state.send_if_modified(modify) {
            self.activity_changes.notify_one();
        }
    }
}

async fn follow(
    client: Arc<impl HostActivityClient>,
    host: RemoteHost,
    mut subscribed: watch::Receiver<TerminalActivitySubscriptions>,
    state: StateUpdates,
    timers: RemoteHostTimerDivisor,
) {
    let mut retry = RetryDelay::new(
        timers.divide(RETRY_DELAY_MIN),
        timers.divide(RETRY_DELAY_MAX),
    );
    loop {
        while subscribed.borrow_and_update().sessions().is_empty() {
            state.modify(stop_running);
            if subscribed.changed().await.is_err() {
                return;
            }
        }
        let delay = match watch_host(&*client, &host, &mut subscribed, &state).await {
            WatchEnd::Unsubscribed => continue,
            WatchEnd::Ran(error) => {
                tracing::debug!(%host, error = format!("{error:#}"), "the host's activity stream ended");
                state.replace(HostFeedState::Connecting);
                retry.after(true)
            }
            WatchEnd::Unsupported(reason) => {
                tracing::info!(%host, %reason, "the host's Mimux streams no activity");
                state.replace(HostFeedState::Down);
                timers.divide(UNSUPPORTED_RETRY_DELAY)
            }
            WatchEnd::Failed(error) => {
                tracing::debug!(%host, error = format!("{error:#}"), "the host's activity stream did not start");
                state.replace(HostFeedState::Down);
                retry.after(false)
            }
        };
        tokio::time::sleep(delay).await;
    }
}

/// Leaves a stream that stopped for want of sessions to start again when it has some.
fn stop_running(state: &mut HostFeedState) -> bool {
    let running = matches!(state, HostFeedState::Running(_));
    if running {
        *state = HostFeedState::Connecting;
    }
    running
}

enum WatchEnd {
    /// No session is left to follow.
    Unsubscribed,
    /// The stream ended after reporting activity.
    Ran(anyhow::Error),
    Unsupported(String),
    /// The stream ended before reporting any activity.
    Failed(anyhow::Error),
}

/// Runs one stream, keeping it subscribed to `subscribed` and `state` running its reports.
async fn watch_host(
    client: &impl HostActivityClient,
    host: &RemoteHost,
    subscribed: &mut watch::Receiver<TerminalActivitySubscriptions>,
    state: &StateUpdates,
) -> WatchEnd {
    let mut watch = match client.watch_activity() {
        Ok(watch) => watch,
        Err(error) => return WatchEnd::Failed(error),
    };
    let mut sent = subscribed.borrow_and_update().clone();
    if let Err(error) = watch
        .send(terminal_activity::encode_host_subscription(&sent))
        .await
    {
        return WatchEnd::Failed(error);
    }
    let mut inflater = TerminalActivityFrameInflater::default();
    let mut reported = TerminalActivitySnapshot::Unavailable;
    let mut ran = false;
    let ended = |error: anyhow::Error, ran: bool| {
        if ran {
            WatchEnd::Ran(error)
        } else {
            WatchEnd::Failed(error)
        }
    };
    let first_frame_due = tokio::time::Instant::now() + FIRST_FRAME_TIMEOUT;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(first_frame_due), if !ran => {
                return WatchEnd::Failed(anyhow::anyhow!(
                    "{host} reported no activity within {FIRST_FRAME_TIMEOUT:?}"
                ));
            }
            changed = subscribed.changed() => {
                if changed.is_err() {
                    return WatchEnd::Unsubscribed;
                }
                let next = subscribed.borrow_and_update().clone();
                if next.sessions().is_empty() {
                    return WatchEnd::Unsubscribed;
                }
                if next != sent {
                    if let Err(error) = watch
                        .send(terminal_activity::encode_host_subscription(&next))
                        .await
                    {
                        return ended(error, ran);
                    }
                    sent = next;
                }
            }
            frame = watch.next_frame() => {
                let frame = match frame {
                    Ok(frame) => frame,
                    Err(HostActivityWatchError::Unsupported(reason)) if !ran => {
                        return WatchEnd::Unsupported(reason);
                    }
                    Err(error) => return ended(error.into(), ran),
                };
                let Ok(next) = inflater
                    .inflate(frame)
                    .and_then(|frame| terminal_activity::decode_following(&reported, &frame))
                else {
                    return ended(anyhow::anyhow!("{host} sent an invalid activity frame"), ran);
                };
                reported = next;
                let sessions = match &reported {
                    TerminalActivitySnapshot::Known(activities) => {
                        activities.filtered(|session| session.host().is_none())
                    }
                    TerminalActivitySnapshot::Unavailable => TerminalSessionActivities::default(),
                    TerminalActivitySnapshot::Unsupported => {
                        return WatchEnd::Unsupported(format!(
                            "the Mimux on {host} does not monitor terminal activity"
                        ));
                    }
                };
                ran = true;
                state.modify(|state| {
                    let next = HostFeedState::Running(sessions);
                    if *state == next {
                        return false;
                    }
                    *state = next;
                    true
                });
            }
        }
    }
}

/// A configured host's client for its sessions' observers, which follow the host's stream.
pub(super) struct RemoteSessionClient {
    state: watch::Receiver<HostFeedState>,
    subscriptions: watch::Receiver<TerminalActivitySubscriptions>,
}

impl RemoteSessionClient {
    /// The subscribed session the host names `name`.
    fn subscribed(&self, name: &SessionName) -> Option<TerminalActivitySession> {
        self.subscriptions
            .borrow()
            .sessions()
            .iter()
            .find(|session| session.name() == name)
            .cloned()
    }
}

impl TerminalActivityClient for RemoteSessionClient {
    type Observer = HostSessionObserver;

    /// The host monitor scans hosts' panes; observers of their sessions inspect none.
    fn inspect_panes(
        &self,
    ) -> impl Future<Output = Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError>> + Send
    {
        std::future::ready(Err(TerminalActivityInspectionError::CommandFailed))
    }

    /// Fails while the stream is down or does not follow the session yet, so the worker retries.
    fn observe_output(
        &self,
        name: &SessionName,
    ) -> Result<Self::Observer, TerminalActivityInspectionError> {
        if matches!(*self.state.borrow(), HostFeedState::Down) {
            return Err(TerminalActivityInspectionError::CommandFailed);
        }
        let session = self
            .subscribed(name)
            .ok_or(TerminalActivityInspectionError::CommandFailed)?;
        Ok(HostSessionObserver {
            state: self.state.clone(),
            session,
            seen: None,
        })
    }
}

/// One session's attention as the host's stream reports it: ready at the first version, then
/// host attention at each revision. A new generation, or the session leaving the report, ends it.
pub(super) struct HostSessionObserver {
    state: watch::Receiver<HostFeedState>,
    /// The session as its host names it.
    session: TerminalActivitySession,
    seen: Option<TerminalAttentionVersion>,
}

impl TerminalOutputObserver for HostSessionObserver {
    async fn next_event(&mut self) -> Result<TerminalOutputEvent, TerminalActivityInspectionError> {
        loop {
            let reported = match &*self.state.borrow_and_update() {
                HostFeedState::Down => return Err(TerminalActivityInspectionError::CommandFailed),
                HostFeedState::Connecting => None,
                HostFeedState::Running(activities) => activities
                    .get(&self.session)
                    .and_then(|activity| activity.attention),
            };
            match (self.seen, reported) {
                (None, Some(version)) => {
                    self.seen = Some(version);
                    return Ok(TerminalOutputEvent::Ready);
                }
                (Some(seen), Some(version)) if version.follows(seen) => {
                    self.seen = Some(version);
                    return Ok(TerminalOutputEvent::HostAttention);
                }
                (Some(seen), Some(version)) if version.generation() == seen.generation() => {}
                (Some(_), _) => return Err(TerminalActivityInspectionError::CommandFailed),
                (None, None) => {}
            }
            if self.state.changed().await.is_err() {
                return Err(TerminalActivityInspectionError::CommandFailed);
            }
        }
    }

    async fn shutdown(self) {}

    fn counts_every_attention(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;

    use mimux_models::terminal_activity::TerminalActivitySessionName;

    use super::*;

    fn work() -> TerminalActivitySession {
        TerminalActivitySession::local(
            TerminalActivitySessionName::try_new("work".to_owned()).unwrap(),
        )
    }

    fn running(generation: u64, revision: u64) -> HostFeedState {
        HostFeedState::Running(
            TerminalSessionActivities::try_new([(
                work(),
                TerminalSessionActivity {
                    attention: Some(TerminalAttentionVersion::new(generation, revision)),
                    title: None,
                    tool: None,
                },
            )])
            .unwrap(),
        )
    }

    async fn within<T>(future: impl Future<Output = T>) -> Option<T> {
        tokio::time::timeout(Duration::from_millis(50), future)
            .await
            .ok()
    }

    #[tokio::test]
    async fn host_versions_are_ready_then_attention_until_a_new_generation() {
        let (state, receiver) = watch::channel(HostFeedState::Connecting);
        let mut observer = HostSessionObserver {
            state: receiver,
            session: work(),
            seen: None,
        };
        assert!(within(observer.next_event()).await.is_none());
        state.send_replace(running(5, 3));
        assert_eq!(
            within(observer.next_event()).await.unwrap().unwrap(),
            TerminalOutputEvent::Ready
        );
        state.send_replace(running(5, 3));
        assert!(within(observer.next_event()).await.is_none());
        state.send_replace(running(5, 6));
        assert_eq!(
            within(observer.next_event()).await.unwrap().unwrap(),
            TerminalOutputEvent::HostAttention
        );
        state.send_replace(running(6, 0));
        assert!(within(observer.next_event()).await.unwrap().is_err());
    }

    #[tokio::test]
    async fn host_observers_end_when_the_stream_restarts_or_fails() {
        for next in [HostFeedState::Connecting, HostFeedState::Down] {
            let (state, receiver) = watch::channel(running(5, 0));
            let mut observer = HostSessionObserver {
                state: receiver,
                session: work(),
                seen: None,
            };
            observer.next_event().await.unwrap();
            state.send_replace(next);
            assert!(within(observer.next_event()).await.unwrap().is_err());
        }
    }

    #[tokio::test]
    async fn observers_start_only_for_followed_sessions_while_the_stream_is_not_down() {
        let (state, state_receiver) = watch::channel(HostFeedState::Connecting);
        let (subscriptions, subscriptions_receiver) =
            watch::channel(TerminalActivitySubscriptions::default());
        let client = RemoteSessionClient {
            state: state_receiver,
            subscriptions: subscriptions_receiver,
        };
        let name = work().name().clone();
        assert!(client.observe_output(&name).is_err(), "unfollowed");
        subscriptions
            .send_replace(TerminalActivitySubscriptions::try_new(vec![work()], None).unwrap());
        let observer = client.observe_output(&name).unwrap();
        assert!(observer.counts_every_attention());
        state.send_replace(HostFeedState::Down);
        assert!(client.observe_output(&name).is_err(), "down");
    }
}
