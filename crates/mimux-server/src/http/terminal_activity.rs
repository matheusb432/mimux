use std::time::Duration;

use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse as _, Response},
};
use mimux_models::terminal_activity::TerminalActivitySnapshot;
use mimux_wire::{
    terminal::{HEARTBEAT_PERIOD_MS, LIVENESS_TIMEOUT_MS},
    terminal_activity::{self, TerminalActivityClientFrame, TerminalActivityServerFrame},
};
use tokio::sync::watch;

use crate::{state::AppState, terminal_activity::TerminalActivitySubscription};

pub(super) async fn handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    axum::Extension(access): axum::Extension<crate::connections::ConnectionAccess>,
) -> Response {
    let Some(monitor) = state.terminal_activity else {
        return ws.on_upgrade(|mut socket| async move {
            let _ = send(
                &mut socket,
                &TerminalActivityServerFrame::Snapshot(TerminalActivitySnapshot::Unsupported),
            )
            .await;
        });
    };
    let Some((updates, subscription)) = monitor.subscribe() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    ws.max_message_size(terminal_activity::TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX)
        .max_frame_size(terminal_activity::TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX)
        .on_upgrade(move |socket| async move {
            watch_activity(socket, updates, subscription, access.cancellation).await;
        })
}

async fn send(socket: &mut WebSocket, frame: &TerminalActivityServerFrame) -> bool {
    matches!(
        tokio::time::timeout(
            Duration::from_secs(1),
            socket.send(Message::binary(terminal_activity::encode(frame)))
        )
        .await,
        Ok(Ok(()))
    )
}

async fn watch_activity(
    mut socket: WebSocket,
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
            message = socket.recv() => {
                match message {
                    Some(Ok(Message::Binary(bytes))) => {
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
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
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
