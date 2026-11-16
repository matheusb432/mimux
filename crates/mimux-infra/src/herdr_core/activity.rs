//! Terminal activity on herdr-core: one `hc events` stream keeps a view of this machine's
//! sessions, which scans read and each session's observer follows.

use std::{
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use mimux_application::ports::terminal_activity_client::{
    TerminalActivityClient, TerminalActivityInspectionError, TerminalOutputEvent,
    TerminalOutputObserver, TerminalPaneInspection,
};
use mimux_models::SessionName;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, BufReader},
    sync::{broadcast, watch},
    task::JoinHandle,
};

use super::{
    HerdrCore,
    events::{EventSnapshot, HerdrCoreView, SessionChange},
};
use crate::multiplexer::driver::MultiplexerDriver as _;

/// Bounds one line of the stream; a snapshot of every terminal is the longest.
const EVENT_LINE_BYTES_MAX: usize = 4 * 1024 * 1024;
/// herdr-core sends a heartbeat every 15 seconds while it has no event to send.
const EVENT_SILENCE_MAX: Duration = Duration::from_secs(45);
/// How long a scan waits for the stream's first snapshot.
const FIRST_SNAPSHOT_WAIT_MAX: Duration = Duration::from_secs(5);
const RECONNECT_DELAY_MIN: Duration = Duration::from_secs(1);
const RECONNECT_DELAY_MAX: Duration = Duration::from_secs(30);
/// Bounds the changes an observer has not read yet; one that falls further behind ends, and its
/// worker starts a new attention generation.
const CHANGES_QUEUE_MAX: usize = 256;

/// What the stream reports to observers.
#[derive(Clone, Debug)]
enum StreamChange {
    Session(SessionName, SessionChange),
    /// The stream failed and could not reconnect, so the view is unknown.
    Lost,
}

/// Follows this machine's herdr-core sessions through one `hc events` stream, which starts with
/// the first scan or observer and stops when the last clone drops.
///
/// Attention comes only from programs' OSC 7501 status reports: bells, desktop notifications, and
/// long commands raise none.
#[derive(Clone)]
pub struct HerdrCoreActivity {
    shared: Arc<Shared>,
}

struct Shared {
    core: HerdrCore,
    view: watch::Sender<Option<Arc<Vec<TerminalPaneInspection>>>>,
    changes: broadcast::Sender<StreamChange>,
    follower: Mutex<Option<AbortOnDrop>>,
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl HerdrCoreActivity {
    #[must_use]
    pub fn new(core: HerdrCore) -> Self {
        Self {
            shared: Arc::new(Shared {
                core,
                view: watch::channel(None).0,
                changes: broadcast::channel(CHANGES_QUEUE_MAX).0,
                follower: Mutex::new(None),
            }),
        }
    }

    /// The core whose terminals this follows.
    #[must_use]
    pub fn core(&self) -> &HerdrCore {
        &self.shared.core
    }

    /// Starts the stream once, on the caller's runtime.
    fn follow(&self) {
        let mut follower = self
            .shared
            .follower
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if follower.is_none() {
            *follower = Some(AbortOnDrop(tokio::spawn(follow_events(
                self.shared.core.clone(),
                self.shared.view.clone(),
                self.shared.changes.clone(),
            ))));
        }
    }
}

impl TerminalActivityClient for HerdrCoreActivity {
    type Observer = HerdrCoreObserver;

    async fn inspect_panes(
        &self,
    ) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
        self.follow();
        let mut view = self.shared.view.subscribe();
        let listed = tokio::time::timeout(FIRST_SNAPSHOT_WAIT_MAX, view.wait_for(Option::is_some))
            .await
            .map_err(|_| TerminalActivityInspectionError::Timeout)?
            .map_err(|_| TerminalActivityInspectionError::CommandFailed)?
            .as_deref()
            .cloned()
            .unwrap_or_default();
        Ok(listed)
    }

    fn observe_output(
        &self,
        name: &SessionName,
    ) -> Result<Self::Observer, TerminalActivityInspectionError> {
        self.follow();
        let changes = self.shared.changes.subscribe();
        let listed = self
            .shared
            .view
            .borrow()
            .as_ref()
            .is_some_and(|panes| panes.iter().any(|pane| &pane.session_name == name));
        if !listed {
            return Err(TerminalActivityInspectionError::CommandFailed);
        }
        Ok(HerdrCoreObserver {
            session: name.clone(),
            changes,
            ready: false,
        })
    }
}

/// Follows one session's changes in the shared stream.
pub struct HerdrCoreObserver {
    session: SessionName,
    changes: broadcast::Receiver<StreamChange>,
    ready: bool,
}

impl TerminalOutputObserver for HerdrCoreObserver {
    async fn next_event(&mut self) -> Result<TerminalOutputEvent, TerminalActivityInspectionError> {
        if !std::mem::replace(&mut self.ready, true) {
            return Ok(TerminalOutputEvent::Ready);
        }
        loop {
            let (session, change) = match self.changes.recv().await {
                Ok(StreamChange::Session(session, change)) => (session, change),
                Ok(StreamChange::Lost) | Err(broadcast::error::RecvError::Closed) => {
                    return Err(TerminalActivityInspectionError::CommandFailed);
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    return Err(TerminalActivityInspectionError::InvalidOutput);
                }
            };
            if session == self.session {
                return output_event(change);
            }
        }
    }

    async fn shutdown(self) {}

    fn counts_every_attention(&self) -> bool {
        true
    }
}

fn output_event(
    change: SessionChange,
) -> Result<TerminalOutputEvent, TerminalActivityInspectionError> {
    match change {
        SessionChange::Attention(notice) => Ok(TerminalOutputEvent::ProgramAttention(notice)),
        SessionChange::TitleSet => Ok(TerminalOutputEvent::TitleSet),
        SessionChange::Ended => Err(TerminalActivityInspectionError::CommandFailed),
    }
}

/// Keeps the view current, reconnecting with backoff; a reconnect's snapshot reports what
/// changed while the stream was down.
async fn follow_events(
    core: HerdrCore,
    view: watch::Sender<Option<Arc<Vec<TerminalPaneInspection>>>>,
    changes: broadcast::Sender<StreamChange>,
) {
    let mut state: Option<HerdrCoreView> = None;
    let mut delay = RECONNECT_DELAY_MIN;
    let mut failing = false;
    loop {
        let result = follow_stream(&core, &mut state, &view, &changes).await;
        let connected = matches!(
            result,
            Ok(())
                | Err(StreamError::Ended {
                    connected: true,
                    ..
                })
        );
        match result {
            Ok(()) => tracing::debug!("herdr-core event stream ended"),
            Err(error) if !failing => {
                tracing::warn!(%error, "following herdr-core events failed");
            }
            Err(error) => tracing::debug!(%error, "following herdr-core events failed again"),
        }
        if connected {
            delay = RECONNECT_DELAY_MIN;
            failing = false;
        } else {
            failing = true;
            if state.take().is_some() {
                view.send_replace(None);
                let _ = changes.send(StreamChange::Lost);
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(RECONNECT_DELAY_MAX);
    }
}

#[derive(Debug, thiserror::Error)]
enum StreamError {
    #[error("starting `hc events` failed: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("{reason}")]
    Ended { reason: String, connected: bool },
}

/// Follows one `hc events` process until its output ends or fails.
async fn follow_stream(
    core: &HerdrCore,
    state: &mut Option<HerdrCoreView>,
    view: &watch::Sender<Option<Arc<Vec<TerminalPaneInspection>>>>,
    changes: &broadcast::Sender<StreamChange>,
) -> Result<(), StreamError> {
    let mut command = tokio::process::Command::from(core.command(None));
    command
        .args(["events", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(StreamError::Spawn)?;
    let Some(stdout) = child.stdout.take() else {
        return Err(StreamError::Ended {
            reason: "`hc events` gave no output".to_owned(),
            connected: false,
        });
    };
    let mut lines = BufReader::new(stdout);
    let mut line = Vec::new();
    let ended = |reason: String, connected: bool| StreamError::Ended { reason, connected };
    match read_line(&mut lines, &mut line).await {
        Ok(true) => {}
        Ok(false) => {
            return Err(ended(
                "`hc events` ended before its snapshot".to_owned(),
                false,
            ));
        }
        Err(reason) => return Err(ended(reason, false)),
    }
    let snapshot = EventSnapshot::decode(&line).map_err(|error| ended(error.to_string(), false))?;
    // A first snapshot changes nothing the view knew; a reconnect's reports what changed.
    let current = state.get_or_insert_with(HerdrCoreView::default);
    let reported = current.recover(snapshot);
    publish(current, reported, view, changes);
    loop {
        match read_line(&mut lines, &mut line).await {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(reason) => return Err(ended(reason, true)),
        }
        let reported = current
            .apply(&line)
            .map_err(|error| ended(error.to_string(), true))?;
        publish(current, reported, view, changes);
    }
}

fn publish(
    current: &HerdrCoreView,
    reported: Vec<(SessionName, SessionChange)>,
    view: &watch::Sender<Option<Arc<Vec<TerminalPaneInspection>>>>,
    changes: &broadcast::Sender<StreamChange>,
) {
    let panes = current.panes();
    view.send_if_modified(|published| {
        if published.as_deref() == Some(&panes) {
            return false;
        }
        *published = Some(Arc::new(panes));
        true
    });
    for (session, change) in reported {
        let _ = changes.send(StreamChange::Session(session, change));
    }
}

/// Reads the next line into `line` without its newline, `false` at the end of the output.
async fn read_line(
    reader: &mut BufReader<impl AsyncRead + Unpin>,
    line: &mut Vec<u8>,
) -> Result<bool, String> {
    line.clear();
    let limit = u64::try_from(EVENT_LINE_BYTES_MAX).unwrap_or(u64::MAX) + 1;
    let read = tokio::time::timeout(
        EVENT_SILENCE_MAX,
        (&mut *reader).take(limit).read_until(b'\n', line),
    )
    .await
    .map_err(|_| "herdr-core sent no event or heartbeat in time".to_owned())?
    .map_err(|error| format!("reading `hc events` failed: {error}"))?;
    if read == 0 {
        return Ok(false);
    }
    if line.last() != Some(&b'\n') {
        return Err(if line.len() > EVENT_LINE_BYTES_MAX {
            "`hc events` printed a line past its bound".to_owned()
        } else {
            "`hc events` ended within a line".to_owned()
        });
    }
    line.pop();
    Ok(true)
}
