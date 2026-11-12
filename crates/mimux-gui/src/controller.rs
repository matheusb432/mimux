//! What the desktop, quake, and Ask tasks share as each drives its window shell: following the
//! server, telling the window what changed, and, for a task that keeps its own sessions, keying
//! their tabs apart from the pickers', reconnecting its requests, and naming its last failure.

use std::time::Duration;

use mimux_application::ghostty::ports::{DesktopRenderer as _, NativeTabCloseReason};
use mimux_models::HostSession;
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time::Instant,
};

use crate::{
    desktop::{
        renderer::ShellRenderer,
        server_updates::{Interests, ServerUpdate, follow_server_updates},
    },
    server_access::ServerAccess,
    window_shell::{ShellCommand, ShellEvent},
};

/// Server updates waiting for a task; a full queue holds the streams back.
const UPDATE_CAPACITY: usize = 16;
/// How long a stopping task lets its streams close before abandoning them.
const UPDATES_STOP_TIMEOUT: Duration = Duration::from_secs(1);

/// Follows the server for a task, in a task of its own, until [`Self::stop`].
pub(crate) struct ServerFollower {
    updates: mpsc::Receiver<ServerUpdate>,
    following: JoinHandle<()>,
}

impl ServerFollower {
    /// Starts following what `interests` name; a later change to them reaches the open
    /// connection's streams.
    pub(crate) fn spawn(access: ServerAccess, interests: Interests) -> Self {
        let (sender, updates) = mpsc::channel(UPDATE_CAPACITY);
        Self {
            updates,
            following: tokio::spawn(follow_server_updates(access, interests, sender)),
        }
    }

    /// The next update; `None` only once the follower stopped on its own, which it does when the
    /// task drops the senders of its interests.
    pub(crate) async fn next(&mut self) -> Option<ServerUpdate> {
        self.updates.recv().await
    }

    /// Stops listening, which ends the follower, and lets its streams close, abandoning them after
    /// [`UPDATES_STOP_TIMEOUT`].
    pub(crate) async fn stop(self) {
        let Self {
            updates,
            mut following,
        } = self;
        drop(updates);
        if tokio::time::timeout(UPDATES_STOP_TIMEOUT, &mut following)
            .await
            .is_err()
        {
            following.abort();
        }
    }
}

/// Tells the follower about `next` unless it already follows that.
pub(crate) fn replace_if_changed<T: PartialEq>(sender: &watch::Sender<T>, next: T) {
    sender.send_if_modified(|current| {
        let changed = *current != next;
        if changed {
            *current = next;
        }
        changed
    });
}

/// The last value of one kind that the window took, so a task sends each change once.
pub(crate) struct PublishedOnce<T> {
    taken: Option<T>,
}

impl<T> Default for PublishedOnce<T> {
    fn default() -> Self {
        Self { taken: None }
    }
}

impl<T: Clone + PartialEq> PublishedOnce<T> {
    /// Sends `value` as `command` unless the window took it last. A value the window did not take
    /// in time goes again on the next call.
    pub(crate) async fn notify(
        &mut self,
        renderer: &ShellRenderer,
        value: &T,
        command: impl FnOnce(T) -> ShellCommand,
    ) {
        if self.taken.as_ref() != Some(value) && renderer.notify(command(value.clone())).await {
            self.taken = Some(value.clone());
        }
    }
}

/// How a task that keeps its own sessions keys their tabs: its prefix before the session's key,
/// which sets them apart from the pickers' tabs, whose keys hold no colon.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SessionTabKeys {
    prefix: &'static str,
}

impl SessionTabKeys {
    /// Keys with `prefix`, a name and a colon; any other prefix fails the build of a constant.
    pub(crate) const fn new(prefix: &'static str) -> Self {
        assert!(
            matches!(prefix.as_bytes(), [_, .., b':']),
            "a session tab key prefix is a name and a colon"
        );
        Self { prefix }
    }

    pub(crate) fn key(self, session: &HostSession) -> String {
        format!("{}{}", self.prefix, session.key())
    }

    pub(crate) fn is_session(self, key: &str) -> bool {
        key.starts_with(self.prefix)
    }

    /// The session a tab keyed `key` shows; `None` for a picker.
    pub(crate) fn session(self, key: &str) -> Option<HostSession> {
        HostSession::from_key(key.strip_prefix(self.prefix)?)
    }
}

/// Closes every tab but the session tabs `keys` name: the pickers.
pub(crate) async fn close_pickers(
    renderer: &ShellRenderer,
    keys: SessionTabKeys,
) -> anyhow::Result<()> {
    for tab in renderer.tabs().await? {
        if !keys.is_session(&tab.key) {
            renderer.close_tab(tab.id).await?;
        }
    }
    Ok(())
}

/// Focuses the tab `keys` give `session`, when the window has one.
pub(crate) async fn focus_session(
    renderer: &ShellRenderer,
    keys: SessionTabKeys,
    session: &HostSession,
) -> anyhow::Result<()> {
    let key = keys.key(session);
    if let Some(tab) = renderer.tabs().await?.iter().find(|tab| tab.key == key) {
        renderer.focus_tab(tab.id).await?;
    }
    Ok(())
}

/// The first wait before a failed reconnect is tried again, doubling after each further failure
/// up to [`RECONNECT_RETRY_DELAY_MAX`].
const RECONNECT_RETRY_DELAY_MIN: Duration = Duration::from_millis(500);
const RECONNECT_RETRY_DELAY_MAX: Duration = Duration::from_secs(5);

/// Whether a task that keeps its own sessions reaches its server with requests, and the message
/// its status names: why the last request failed, or why the task is reconnecting.
#[derive(Debug)]
pub(crate) struct ServerConnection {
    reach: Reach,
    message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Reach {
    Connected,
    /// The follower lost the server; the first update of its next connection reconnects the task.
    Lost,
    /// Reconnecting failed while the follower reaches the server, so the task tries again at
    /// `retry_at`, having waited `delay`.
    Retrying {
        retry_at: Instant,
        delay: Duration,
    },
}

impl ServerConnection {
    /// A connected task whose status names `message`, empty for none.
    pub(crate) const fn new(message: String) -> Self {
        Self {
            reach: Reach::Connected,
            message,
        }
    }

    pub(crate) const fn connected(&self) -> bool {
        matches!(self.reach, Reach::Connected)
    }

    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    /// The follower lost the server, which `message` names until the task reconnects.
    pub(crate) fn lost(&mut self, message: String) {
        self.reach = Reach::Lost;
        self.message = message;
    }

    /// Records whether reconnecting the task's requests worked, and returns whether it did. A
    /// failure is named and tried again after a delay that grows with each failure in a row.
    pub(crate) fn reconnected(&mut self, result: anyhow::Result<()>) -> bool {
        let error = match result {
            Ok(()) => {
                self.reach = Reach::Connected;
                self.message.clear();
                return true;
            }
            Err(error) => format!("{error:#}"),
        };
        let delay = match self.reach {
            Reach::Retrying { delay, .. } => (delay * 2).min(RECONNECT_RETRY_DELAY_MAX),
            Reach::Connected | Reach::Lost => RECONNECT_RETRY_DELAY_MIN,
        };
        let message = format!("Reconnecting… the last attempt failed: {error}");
        if message != self.message {
            tracing::warn!(error, "reconnecting to the server failed");
        }
        self.reach = Reach::Retrying {
            retry_at: Instant::now() + delay,
            delay,
        };
        self.message = message;
        false
    }

    /// Names a request's failure until the next request's outcome replaces it.
    pub(crate) fn report(&mut self, error: &anyhow::Error) {
        self.message = format!("{error:#}");
    }

    /// Clears the last request's failure when `event` is a request whose outcome replaces it;
    /// while the task reconnects, the message says so instead.
    pub(crate) fn clear_failure_for(&mut self, event: &ShellEvent) {
        if self.connected() && replaces_failure(event) {
            self.message.clear();
        }
    }

    /// Waits until a failed reconnect is due another attempt; forever while none failed.
    pub(crate) fn retry_due(&self) -> impl Future<Output = ()> + use<> {
        let retry_at = match self.reach {
            Reach::Retrying { retry_at, .. } => Some(retry_at),
            Reach::Connected | Reach::Lost => None,
        };
        async move {
            match retry_at {
                Some(retry_at) => tokio::time::sleep_until(retry_at).await,
                None => std::future::pending().await,
            }
        }
    }
}

/// Whether `event` is a request whose outcome replaces the previous request's failure, which a
/// task that keeps its own sessions names in its status. A terminal that stopped is no request,
/// and uploads report in their own status.
const fn replaces_failure(event: &ShellEvent) -> bool {
    match event {
        ShellEvent::Closed { reason, .. } => matches!(reason, NativeTabCloseReason::User),
        ShellEvent::NewTab
        | ShellEvent::Open(_)
        | ShellEvent::StartScratch { .. }
        | ShellEvent::StartProjectShell { .. }
        | ShellEvent::OpenProjectSession { .. }
        | ShellEvent::Kill(_)
        | ShellEvent::RefreshSessions
        | ShellEvent::SelectProfile(_)
        | ShellEvent::Palette(_)
        | ShellEvent::Summon(_) => true,
        ShellEvent::Viewed(_)
        | ShellEvent::Upload(_)
        | ShellEvent::WindowClosing
        | ShellEvent::SummarizeProfiles
        | ShellEvent::Agent(_)
        | ShellEvent::MoveTabs(_)
        | ShellEvent::TaskPicker(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHost, SessionName};

    use super::*;

    #[test]
    fn session_tab_keys_name_the_session_apart_from_picker_keys() {
        const KEYS: SessionTabKeys = SessionTabKeys::new("quake:");
        let local = HostSession::local(SessionName::try_new("settings".to_owned()).unwrap());
        let remote = HostSession::remote(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            SessionName::try_new("alpha".to_owned()).unwrap(),
        );
        assert_eq!(KEYS.key(&local), "quake:settings");
        assert_eq!(KEYS.key(&remote), "quake:notebook:alpha");
        for session in [local, remote] {
            assert!(KEYS.is_session(&KEYS.key(&session)));
            assert_eq!(KEYS.session(&KEYS.key(&session)), Some(session));
        }
        // The startup picker's and a requested picker's keys.
        for picker in ["", "settings"] {
            assert!(!KEYS.is_session(picker), "{picker:?}");
            assert_eq!(KEYS.session(picker), None);
        }
    }

    fn status(message: &str) -> crate::window_shell::DesktopStatus {
        crate::window_shell::DesktopStatus {
            message: message.to_owned(),
            ..Default::default()
        }
    }

    /// The messages of the statuses the window received so far.
    fn received(window: &mut mpsc::Receiver<ShellCommand>) -> Vec<String> {
        std::iter::from_fn(|| match window.try_recv().ok()? {
            ShellCommand::Status(status) => Some(status.message),
            _ => None,
        })
        .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_value_goes_to_the_window_once_unless_the_window_did_not_take_it() {
        let (commands, mut window) = mpsc::channel(1);
        let renderer = ShellRenderer::new(commands);
        let mut published = PublishedOnce::default();

        published
            .notify(&renderer, &status("a"), ShellCommand::Status)
            .await;
        assert_eq!(received(&mut window), ["a"]);
        published
            .notify(&renderer, &status("a"), ShellCommand::Status)
            .await;
        assert_eq!(received(&mut window), Vec::<String>::new());

        // A full window drops the change past the renderer's timeout, so it goes again.
        renderer
            .notify(ShellCommand::Status(status("filler")))
            .await;
        published
            .notify(&renderer, &status("b"), ShellCommand::Status)
            .await;
        assert_eq!(received(&mut window), ["filler"]);
        published
            .notify(&renderer, &status("b"), ShellCommand::Status)
            .await;
        assert_eq!(received(&mut window), ["b"]);
    }

    /// How long the next retry of a failed reconnect waits; `None` while none is due.
    async fn retry_delay(connection: &ServerConnection) -> Option<Duration> {
        let started = Instant::now();
        tokio::time::timeout(Duration::from_secs(60), connection.retry_due())
            .await
            .ok()
            .map(|()| started.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_reconnect_stays_named_and_is_retried_ever_later_until_it_works() {
        let refused = || Err(anyhow::anyhow!("connection refused"));
        let mut connection = ServerConnection::new(String::new());
        connection.lost("Reconnecting…".to_owned());
        assert!(!connection.connected());
        assert_eq!(
            retry_delay(&connection).await,
            None,
            "the follower reconnects"
        );

        assert!(!connection.reconnected(refused()));
        assert!(!connection.connected());
        assert!(
            connection.message().contains("connection refused"),
            "{}",
            connection.message()
        );
        assert_eq!(
            retry_delay(&connection).await,
            Some(RECONNECT_RETRY_DELAY_MIN)
        );
        connection.clear_failure_for(&ShellEvent::NewTab);
        assert!(
            connection.message().contains("connection refused"),
            "a request leaves the reconnect's failure named"
        );
        let mut delays = Vec::new();
        for _ in 0..5 {
            connection.reconnected(refused());
            delays.push(retry_delay(&connection).await.unwrap().as_secs_f32());
        }
        assert_eq!(delays, [1.0, 2.0, 4.0, 5.0, 5.0]);

        // Losing the server again leaves the next try to the follower and starts the delay over.
        connection.lost("Reconnecting…".to_owned());
        assert_eq!(retry_delay(&connection).await, None);
        connection.reconnected(refused());
        assert_eq!(
            retry_delay(&connection).await,
            Some(RECONNECT_RETRY_DELAY_MIN)
        );

        assert!(connection.reconnected(Ok(())));
        assert!(connection.connected());
        assert_eq!(connection.message(), "");
        assert_eq!(retry_delay(&connection).await, None);
    }

    #[test]
    fn a_request_replaces_the_last_failure_once_connected() {
        let mut connection = ServerConnection::new("the startup project failed".to_owned());
        connection.clear_failure_for(&ShellEvent::Viewed(None));
        assert_eq!(connection.message(), "the startup project failed");
        connection.clear_failure_for(&ShellEvent::NewTab);
        assert_eq!(connection.message(), "");

        connection.report(&anyhow::anyhow!("starting quake-1").context("opening a tab"));
        assert_eq!(connection.message(), "opening a tab: starting quake-1");
        assert!(
            connection.connected(),
            "a failed request keeps the connection"
        );
    }
}
