use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use mimux_models::terminal_activity::TerminalActivitySnapshot;
use mimux_wire::{
    streaming::StreamMessage,
    terminal::{HEARTBEAT_PERIOD_MS, LIVENESS_TIMEOUT_MS},
    terminal_activity::{self, TerminalActivityClientFrame, TerminalActivityServerFrame},
};
use tokio::sync::watch;

use super::StreamSocket;
use crate::{state::AppState, terminal_activity::TerminalActivitySubscription};

pub(super) async fn handler(
    mut socket: StreamSocket,
    state: AppState,
    access: crate::connections::ConnectionAccess,
) {
    let Some(monitor) = state.terminal_activity else {
        let _ = send(
            &mut socket,
            &TerminalActivityServerFrame::Snapshot(TerminalActivitySnapshot::Unsupported),
        )
        .await;
        return;
    };
    let Some((updates, subscription)) = monitor.subscribe() else {
        return;
    };
    watch_activity(socket, updates, subscription, access.cancellation).await;
}

async fn send(socket: &mut StreamSocket, frame: &TerminalActivityServerFrame) -> bool {
    matches!(
        tokio::time::timeout(
            Duration::from_secs(1),
            socket.send(StreamMessage::binary(terminal_activity::encode(frame)))
        )
        .await,
        Ok(Ok(()))
    )
}

async fn watch_activity(
    mut socket: StreamSocket,
    mut updates: watch::Receiver<TerminalActivitySnapshot>,
    subscription: TerminalActivitySubscription,
    cancellation: crate::connections::ConnectionCancellation,
) {
    let initial = updates.borrow_and_update().clone();
    if !send(&mut socket, &TerminalActivityServerFrame::Snapshot(initial)).await {
        return;
    }
    let mut heartbeat = tokio::time::interval(Duration::from_millis(HEARTBEAT_PERIOD_MS));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut seen = tokio::time::Instant::now();
    loop {
        tokio::select! {
            () = cancellation.cancelled() => return,
            result = updates.changed() => {
                if result.is_err() { return; }
                let snapshot = updates.borrow_and_update().clone();
                if !send(&mut socket, &TerminalActivityServerFrame::Snapshot(snapshot)).await { return; }
            }
            message = socket.next() => {
                match message {
                    Some(Ok(StreamMessage::Binary(bytes))) => {
                        seen = tokio::time::Instant::now();
                        match terminal_activity::decode_client(&bytes) {
                            Ok(TerminalActivityClientFrame::HeartbeatAck) => {},
                            Ok(TerminalActivityClientFrame::Subscribe(sessions)) => {
                                if !subscription.set_sessions(sessions) { return; }
                            }
                            Ok(TerminalActivityClientFrame::Refresh) => {
                                let snapshot = updates.borrow_and_update().clone();
                                if !send(&mut socket, &TerminalActivityServerFrame::Snapshot(snapshot)).await { return; }
                            }
                            Err(_) => return,
                        }
                    }
                    _ => return,
                }
            }
            _ = heartbeat.tick() => {
                if seen.elapsed() >= Duration::from_millis(LIVENESS_TIMEOUT_MS)
                    || !send(&mut socket, &TerminalActivityServerFrame::Heartbeat).await {
                    return;
                }
            }
        }
    }
}
