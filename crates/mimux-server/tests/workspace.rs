#![cfg(test)]

//! Replicates records between hermetic servers, and drives one server's record stream.

use std::{process::Stdio, time::Duration};

use mimux_models::workspace::WorkspaceRecordId;
use mimux_replica_models::{PresenceList, RecordPage, ReplicaAnnouncement};
use mimux_wire::pb;

use crate::support;

#[cfg(target_os = "linux")]
mod power_announcement;
mod replication;
mod stream;

/// Bounds each wait for a stream to send what a test expects.
const STREAM_WAIT_MAX: Duration = Duration::from_secs(20);

fn spawn_hermetic(root: &std::path::Path) -> support::ServerProcess {
    support::migrate_data_home(&root.join(".run/dev-state/data"));
    support::spawn_on_free_port(|port| {
        support::server_command(root, &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

/// What a record stream sent next: its announcement, a page of records, or a presence list.
enum Sent {
    Announcement(ReplicaAnnouncement),
    Records(RecordPage),
    /// A module's presence list, which no test here publishes.
    Presence,
}

async fn next_sent(stream: &mut support::streaming::ClientStream) -> Option<Sent> {
    let response = tokio::time::timeout(
        STREAM_WAIT_MAX,
        stream.message::<pb::WatchWorkspaceResponse>(),
    )
    .await
    .ok()?
    .ok()??;
    match response.response? {
        pb::watch_workspace_response::Response::Announcement(announcement) => Some(
            Sent::Announcement(ReplicaAnnouncement::try_from(announcement).ok()?),
        ),
        pb::watch_workspace_response::Response::Records(records) => Some(Sent::Records(
            mimux_wire::decode_workspace_records(records).ok()?,
        )),
        pb::watch_workspace_response::Response::Presence(presence) => {
            PresenceList::try_from(presence).ok()?;
            Some(Sent::Presence)
        }
    }
}

/// Reads pages until one holds a record `wanted` picks.
async fn record_where(
    stream: &mut support::streaming::ClientStream,
    wanted: impl Fn(&WorkspaceRecordId) -> bool,
) -> Option<mimux_models::workspace::WorkspaceRecord> {
    loop {
        if let Sent::Records(page) = next_sent(stream).await?
            && let Some(record) = page
                .records()
                .iter()
                .filter_map(|record| mimux_wire::decode_workspace_record(record).ok())
                .find(|record| wanted(record.id()))
        {
            return Some(record);
        }
    }
}
