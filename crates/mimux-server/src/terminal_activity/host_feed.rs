//! Follows a configured host's subscribed sessions through the host's own Mimux, with one
//! `mimux terminal activity watch` per host. Its attention versions advance this machine's
//! workers of those sessions, and its titles name them. While it cannot run, the workers observe
//! the sessions through tmux, and they return to it once it runs again.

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
use tokio::{sync::watch, task::JoinHandle};

use crate::retry_delay::RetryDelay;

/// Spaces attempts at a host whose stream fails, as its scans are spaced.
const RETRY: RetryDelay = RetryDelay::new(Duration::from_secs(2), Duration::from_mins(2));
/// Spaces attempts at a host whose Mimux predates activity streams, until an update there.
const UNSUPPORTED_RETRY_DELAY: Duration = Duration::from_mins(10);
/// Bounds how long a stream may take to report anything before its workers fall back to tmux;
/// the host's Mimux sends its first frame as soon as its server answers.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub(super) enum HostFeedState {
    /// Starting, for the first time or after a stream that ran; observers wait for it.
    Connecting,
    /// The host's own sessions as its latest frame reported them, named as the host names them.
    Running(TerminalSessionActivities),
    /// The latest attempt failed before any frame, so observers follow tmux until the stream
    /// runs again.
    Down,
}

/// One host's stream, which runs while it has sessions to follow and ends when dropped.
pub(super) struct HostFeed {
    subscriptions: watch::Sender<TerminalActivitySubscriptions>,
    state: watch::Receiver<HostFeedState>,
    task: JoinHandle<()>,
}

impl HostFeed {
    pub(super) fn start(client: Arc<impl HostActivityClient>, host: RemoteHost) -> Self {
        let (subscriptions, subscribed) = watch::channel(TerminalActivitySubscriptions::default());
        let (state_updates, state) = watch::channel(HostFeedState::Connecting);
        let task = tokio::spawn(follow(client, host, subscribed, state_updates));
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

    /// The client for the host's session observers, which reaches tmux through `client`.
    pub(super) fn session_client<R>(&self, client: Arc<R>) -> RemoteSessionClient<R> {
        RemoteSessionClient {
            client,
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

async fn follow(
    client: Arc<impl HostActivityClient>,
    host: RemoteHost,
    mut subscribed: watch::Receiver<TerminalActivitySubscriptions>,
    state: watch::Sender<HostFeedState>,
) {
    let mut retry = RETRY;
    loop {
        while subscribed.borrow_and_update().sessions().is_empty() {
            state.send_if_modified(stop_running);
            if subscribed.changed().await.is_err() {
                return;
            }
        }
        let delay = match watch_host(&*client, &host, &mut subscribed, &state).await {
            WatchEnd::Unsubscribed => continue,
            WatchEnd::Ran(error) => {
                tracing::debug!(%host, error = format!("{error:#}"), "the host's activity stream ended");
                state.send_replace(HostFeedState::Connecting);
                retry.after(true)
            }
            WatchEnd::Unsupported(reason) => {
                tracing::info!(%host, %reason, "following the host's sessions through tmux");
                state.send_replace(HostFeedState::Down);
                UNSUPPORTED_RETRY_DELAY
            }
            WatchEnd::Failed(error) => {
                tracing::debug!(%host, error = format!("{error:#}"), "the host's activity stream did not start");
                state.send_replace(HostFeedState::Down);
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
    state: &watch::Sender<HostFeedState>,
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
                state.send_if_modified(|state| {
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

/// A configured host's client for its sessions' observers, which follow the host's stream while
/// it runs and tmux otherwise.
pub(super) struct RemoteSessionClient<R> {
    client: Arc<R>,
    state: watch::Receiver<HostFeedState>,
    subscriptions: watch::Receiver<TerminalActivitySubscriptions>,
}

impl<R> RemoteSessionClient<R> {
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

impl<R: TerminalActivityClient> TerminalActivityClient for RemoteSessionClient<R> {
    type Observer = RemoteSessionObserver<R::Observer>;

    async fn inspect_panes(
        &self,
    ) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
        self.client.inspect_panes().await
    }

    fn observe_output(
        &self,
        name: &SessionName,
    ) -> Result<Self::Observer, TerminalActivityInspectionError> {
        let down = matches!(*self.state.borrow(), HostFeedState::Down);
        if let Some(session) = self.subscribed(name).filter(|_| !down) {
            return Ok(RemoteSessionObserver::Host(HostSessionObserver {
                state: self.state.clone(),
                session,
                seen: None,
            }));
        }
        Ok(RemoteSessionObserver::Tmux {
            observer: self.client.observe_output(name)?,
            state: self.state.clone(),
            subscriptions: self.subscriptions.clone(),
            name: name.clone(),
        })
    }
}

pub(super) enum RemoteSessionObserver<O> {
    Host(HostSessionObserver),
    /// Ends once the host's stream runs and follows the session, so its worker moves to it.
    Tmux {
        observer: O,
        state: watch::Receiver<HostFeedState>,
        subscriptions: watch::Receiver<TerminalActivitySubscriptions>,
        name: SessionName,
    },
}

impl<O: TerminalOutputObserver> TerminalOutputObserver for RemoteSessionObserver<O> {
    async fn next_event(&mut self) -> Result<TerminalOutputEvent, TerminalActivityInspectionError> {
        match self {
            Self::Host(observer) => observer.next_event().await,
            Self::Tmux {
                observer,
                state,
                subscriptions,
                name,
            } => tokio::select! {
                event = observer.next_event() => event,
                () = stream_follows(state, subscriptions, name) => {
                    Err(TerminalActivityInspectionError::CommandFailed)
                }
            },
        }
    }

    async fn shutdown(self) {
        match self {
            Self::Host(_) => {}
            Self::Tmux { observer, .. } => observer.shutdown().await,
        }
    }

    fn host_counts_attention(&self) -> bool {
        matches!(self, Self::Host(_))
    }
}

/// Waits until the host's stream runs and follows the session the host names `name`.
async fn stream_follows(
    state: &mut watch::Receiver<HostFeedState>,
    subscriptions: &mut watch::Receiver<TerminalActivitySubscriptions>,
    name: &SessionName,
) {
    loop {
        let running = matches!(*state.borrow_and_update(), HostFeedState::Running(_));
        let subscribed = subscriptions
            .borrow_and_update()
            .sessions()
            .iter()
            .any(|session| session.name() == name);
        if running && subscribed {
            return;
        }
        tokio::select! {
            changed = state.changed() => if changed.is_err() { return std::future::pending().await },
            changed = subscriptions.changed() => if changed.is_err() { return std::future::pending().await },
        }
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

impl HostSessionObserver {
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

    struct SilentObserver;

    impl TerminalOutputObserver for SilentObserver {
        async fn next_event(
            &mut self,
        ) -> Result<TerminalOutputEvent, TerminalActivityInspectionError> {
            std::future::pending().await
        }

        async fn shutdown(self) {}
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
    async fn tmux_observers_end_once_the_stream_runs_and_follows_their_session() {
        let (state, state_receiver) = watch::channel(HostFeedState::Down);
        let (subscriptions, subscriptions_receiver) =
            watch::channel(TerminalActivitySubscriptions::default());
        let mut observer = RemoteSessionObserver::Tmux {
            observer: SilentObserver,
            state: state_receiver,
            subscriptions: subscriptions_receiver,
            name: work().name().clone(),
        };
        assert!(!observer.host_counts_attention());
        state.send_replace(running(5, 0));
        assert!(
            within(observer.next_event()).await.is_none(),
            "a session the stream does not follow stays on tmux"
        );
        subscriptions
            .send_replace(TerminalActivitySubscriptions::try_new(vec![work()], None).unwrap());
        assert!(within(observer.next_event()).await.unwrap().is_err());
    }
}
