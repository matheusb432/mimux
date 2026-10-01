use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use mimux_models::terminal_activity::TerminalActivitySnapshot;
use mimux_wire::terminal_activity::{self, TerminalActivityClientFrame};
use tokio::sync::watch;

use super::StreamSocket;
use crate::{state::AppState, terminal_activity::TerminalActivitySubscription};

pub(super) async fn handler(
    mut socket: StreamSocket,
    state: AppState,
    access: crate::connections::ConnectionAccess,
) {
    let Some(monitor) = state.terminal_activity else {
        let _ = send(&mut socket, &TerminalActivitySnapshot::Unsupported).await;
        return;
    };
    let Some((updates, subscription)) = monitor.subscribe() else {
        return;
    };
    watch_activity(socket, updates, subscription, access.cancellation).await;
}

async fn send(socket: &mut StreamSocket, snapshot: &TerminalActivitySnapshot) -> bool {
    matches!(
        tokio::time::timeout(
            Duration::from_secs(1),
            socket
                .writer
                .send(bytes::Bytes::from(terminal_activity::encode(snapshot)))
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
    if !send(&mut socket, &initial).await {
        return;
    }
    loop {
        tokio::select! {
            () = cancellation.cancelled() => return,
            result = updates.changed() => {
                if result.is_err() { return; }
                let snapshot = updates.borrow_and_update().clone();
                if !send(&mut socket, &snapshot).await { return; }
            }
            message = socket.reader.next() => {
                let Some(Ok(bytes)) = message else { return; };
                match terminal_activity::decode_client(&bytes) {
                    Ok(TerminalActivityClientFrame::Subscribe(sessions)) => {
                        if !subscription.set_sessions(sessions) { return; }
                    }
                    Ok(TerminalActivityClientFrame::Refresh) => {
                        let snapshot = updates.borrow_and_update().clone();
                        if !send(&mut socket, &snapshot).await { return; }
                    }
                    Err(_) => return,
                }
            }
        }
    }
}
