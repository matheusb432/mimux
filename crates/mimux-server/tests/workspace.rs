#![cfg(test)]

//! Replicates the workspace between hermetic servers, and drives one server's record stream.

use std::{process::Stdio, time::Duration};

use mimux_models::workspace::{WorkspaceAnnouncement, WorkspaceRecordId, WorkspaceRecordPage};
use mimux_wire::pb;

use crate::support;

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

/// What a record stream sent next: its announcement or a page of records.
enum Sent {
    Announcement(WorkspaceAnnouncement),
    Records(WorkspaceRecordPage),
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
            Sent::Announcement(WorkspaceAnnouncement::try_from(announcement).ok()?),
        ),
        pb::watch_workspace_response::Response::Records(records) => Some(Sent::Records(
            mimux_wire::decode_workspace_records(records).ok()?,
        )),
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
                .into_records()
                .into_iter()
                .find(|record| wanted(record.id()))
        {
            return Some(record);
        }
    }
}
