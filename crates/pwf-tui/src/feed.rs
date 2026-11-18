//! Follows the server's task change stream on its own connection so that the view can reload
//! when tasks change elsewhere and show when it may be outdated.

use std::time::Duration;

use pwf_client::{
    PwfClient,
    task::{ChangeSeq, TaskChangeEvent},
};
use tokio::sync::mpsc;

const RECONNECT_DELAY: Duration = Duration::from_secs(2);

/// Reports transitions only; heartbeats on a live stream produce no event, so idle views stay
/// quiet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FeedEvent {
    /// The stream caught up; changes before this point are covered by a reload.
    Live,
    /// Tasks changed after the stream went live.
    Changed,
    /// The stream was lost; retries continue in the background.
    Disconnected { reason: String },
}

/// Runs until the receiver closes, reconnecting from the last delivered change.
pub(super) async fn follow(events: mpsc::Sender<FeedEvent>) {
    let mut cursor = None;
    let mut reported_disconnect = false;
    loop {
        let reason = match follow_once(&mut cursor, &mut reported_disconnect, &events).await {
            Ok(()) => "pwf-server ended the change stream".to_string(),
            Err(error) => format!("{error:#}"),
        };
        if events.is_closed() {
            return;
        }
        if !reported_disconnect {
            reported_disconnect = true;
            if events
                .send(FeedEvent::Disconnected { reason })
                .await
                .is_err()
            {
                return;
            }
        }
        tokio::time::sleep(RECONNECT_DELAY).await;
    }
}

async fn follow_once(
    cursor: &mut Option<ChangeSeq>,
    reported_disconnect: &mut bool,
    events: &mpsc::Sender<FeedEvent>,
) -> anyhow::Result<()> {
    let client = PwfClient::connect_local().await?;
    let tasks = client.task();
    let mut stream = match tasks.watch_task_changes(*cursor).await {
        // History was pruned while disconnected; the reload on going live replaces it.
        Err(error) if error.is_out_of_range() => tasks.watch_task_changes(None).await?,
        result => result?,
    };
    let mut live = false;
    while let Some(event) = stream.next().await? {
        let report = match event {
            TaskChangeEvent::Changes(changes) => {
                *cursor = changes.last().map(|change| change.seq).or(*cursor);
                live.then_some(FeedEvent::Changed)
            }
            TaskChangeEvent::Heartbeat { through } => {
                *cursor = Some(through);
                (!live).then_some(FeedEvent::Live)
            }
        };
        if report == Some(FeedEvent::Live) {
            live = true;
            *reported_disconnect = false;
        }
        if let Some(report) = report {
            events.send(report).await?;
        }
    }
    Ok(())
}
