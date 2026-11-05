use std::time::{Duration, Instant};

use futures_util::{SinkExt as _, StreamExt as _};
use mimux_models::terminal_activity::{TerminalActivitySession, TerminalActivitySnapshot};
use mimux_wire::terminal_activity::{self, DecodedClientFrame, TerminalActivityClientFrame};
use subscriber_frames::SubscriberFrames;
use tokio::sync::watch;

use super::StreamSocket;
use crate::{state::AppState, terminal_activity::TerminalActivitySubscription};

mod subscriber_frames;

pub(super) async fn handler(
    mut socket: StreamSocket,
    state: AppState,
    access: crate::connections::ConnectionAccess,
) {
    let Some(monitor) = state.terminal_activity else {
        let _ = send(
            &mut socket,
            terminal_activity::encode(&TerminalActivitySnapshot::Unsupported),
        )
        .await;
        return;
    };
    let Some((updates, subscription)) = monitor.subscribe() else {
        return;
    };
    watch_activity(socket, updates, subscription, access.cancellation).await;
}

async fn send(socket: &mut StreamSocket, frame: Vec<u8>) -> bool {
    matches!(
        tokio::time::timeout(
            Duration::from_secs(1),
            socket.writer.send(bytes::Bytes::from(frame))
        )
        .await,
        Ok(Ok(()))
    )
}

/// One subscriber's view: what it has heard, the session it shows, the sessions it hears when
/// it asked for its own alone, and when held-back titles are due.
struct Subscriber {
    frames: SubscriberFrames,
    viewed: Option<TerminalActivitySession>,
    sessions_heard: Option<Vec<TerminalActivitySession>>,
    retry_at: Option<Instant>,
}

impl Subscriber {
    /// Sends what the subscriber still needs to hear of `current`, returning whether the stream
    /// still works.
    async fn deliver(
        &mut self,
        socket: &mut StreamSocket,
        current: &TerminalActivitySnapshot,
    ) -> bool {
        let filtered;
        let current = match (&self.sessions_heard, current) {
            (Some(heard), TerminalActivitySnapshot::Known(activities)) => {
                filtered = TerminalActivitySnapshot::Known(
                    activities.filtered(|session| heard.contains(session)),
                );
                &filtered
            }
            _ => current,
        };
        let next = self
            .frames
            .next(current, self.viewed.as_ref(), Instant::now());
        self.retry_at = next.retry_at;
        match next.frame {
            Some(frame) => send(socket, frame.encode()).await,
            None => true,
        }
    }
}

async fn sleep_until(retry_at: Option<Instant>) {
    match retry_at {
        Some(retry_at) => tokio::time::sleep_until(retry_at.into()).await,
        None => std::future::pending().await,
    }
}

async fn watch_activity(
    mut socket: StreamSocket,
    mut updates: watch::Receiver<TerminalActivitySnapshot>,
    subscription: TerminalActivitySubscription,
    cancellation: crate::connections::ConnectionCancellation,
) {
    let mut subscriber = Subscriber {
        frames: SubscriberFrames::default(),
        viewed: None,
        sessions_heard: None,
        retry_at: None,
    };
    let initial = updates.borrow_and_update().clone();
    if !subscriber.deliver(&mut socket, &initial).await {
        return;
    }
    loop {
        let current = tokio::select! {
            () = cancellation.cancelled() => return,
            result = updates.changed() => {
                if result.is_err() { return; }
                updates.borrow_and_update().clone()
            }
            () = sleep_until(subscriber.retry_at) => updates.borrow().clone(),
            message = socket.reader.next() => {
                let Some(Ok(bytes)) = message else { return; };
                let Ok(DecodedClientFrame { frame, accepts_changes, subscribed_sessions_only }) =
                    terminal_activity::decode_client_frame(&bytes)
                else {
                    return;
                };
                match frame {
                    TerminalActivityClientFrame::Subscribe(sessions) => {
                        subscriber.frames.accept_changes(accepts_changes);
                        subscriber.viewed = sessions.viewed().cloned();
                        subscriber.sessions_heard =
                            subscribed_sessions_only.then(|| sessions.sessions().to_vec());
                        if !subscription.set_sessions(sessions) { return; }
                    }
                    TerminalActivityClientFrame::Refresh => subscriber.frames.forget_sent(),
                }
                updates.borrow().clone()
            }
        };
        if !subscriber.deliver(&mut socket, &current).await {
            return;
        }
    }
}
