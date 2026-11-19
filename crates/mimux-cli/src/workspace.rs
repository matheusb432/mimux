//! Replicates every module's records with the other boxes: joins and leaves them, reports how
//! each one replicates, and streams this box's records to the peers that pull them over SSH.

use std::fmt::Write as _;

use clap::{Args, Subcommand};
use futures_util::StreamExt as _;
use mimux_client::{request, workspace_join_request};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::{pb, workspace::watch_environment};
use serde_json::json;
use tokio::io::AsyncWriteExt as _;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

#[derive(Debug, Args)]
pub struct Arguments {
    #[command(subcommand)]
    command: WorkspaceCommand,
}

#[derive(Debug, Subcommand)]
enum WorkspaceCommand {
    /// Make a configured host a copy of this box's workspace, keeping only the host's paired
    /// devices, which this box takes too, after backing up both databases; then the boxes
    /// replicate.
    Join {
        host: String,
        /// Report what the host would lose and keep, and what either box would refuse, without
        /// changing either box.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Stop replicating a host on this box only, keeping the workspace as it is.
    Leave { host: String },
    /// Report this box's store, how it replicates each joined host, and what waits to apply.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Copy this box's database whole into `backups` beside it.
    Backup {
        /// Names the copy.
        #[arg(long, default_value = "manual")]
        label: String,
        #[arg(long)]
        json: bool,
    },
    /// Make this box a copy of a host's workspace, keeping only its paired devices, as `join` on
    /// that host asks.
    #[command(hide = true)]
    Adopt {
        host: String,
        /// Only find what this box would refuse, then undo it.
        #[arg(long)]
        rehearse: bool,
        #[arg(long)]
        json: bool,
    },
    /// Stream this box's workspace records as length-prefixed protobuf frames until input
    /// closes, for the peers that pull them over SSH.
    #[command(hide = true)]
    Watch,
}

pub async fn run(port: ConfiguredServerPort, arguments: Arguments) -> Result<Outcome, Error> {
    match arguments.command {
        WorkspaceCommand::Join {
            host,
            dry_run,
            json,
        } => join(port, host, dry_run, json).await,
        WorkspaceCommand::Leave { host } => leave(port, host).await,
        WorkspaceCommand::Status { json } => status(port, json).await,
        WorkspaceCommand::Backup { label, json } => backup(port, label, json).await,
        WorkspaceCommand::Adopt {
            host,
            rehearse,
            json,
        } => adopt(port, host, rehearse, json).await,
        WorkspaceCommand::Watch => watch(port).await,
    }
}

fn refused_json(records: &[pb::WorkspaceRefusedRecord]) -> Vec<serde_json::Value> {
    records
        .iter()
        .map(|record| json!({"kind": record.kind, "key": record.key, "reason": record.reason}))
        .collect()
}

/// Lists, by kind, what the host loses and keeps.
fn write_host_changes(text: &mut String, host: &str, changes: &[pb::WorkspaceHostChanges]) {
    let lists = |changes: &pb::WorkspaceHostChanges| {
        [
            ("deletes", changes.deleted.clone()),
            ("replaces", changes.replaced.clone()),
            ("keeps", changes.kept.clone()),
        ]
    };
    if changes
        .iter()
        .all(|changes| lists(changes).iter().all(|(_, records)| records.is_empty()))
    {
        let _ = writeln!(text, "  {host} already holds this workspace.");
        return;
    }
    for changes in changes {
        for (verb, records) in lists(changes) {
            for record in records {
                let _ = writeln!(text, "  {host} {verb} {record}");
            }
        }
    }
}

fn write_refused(text: &mut String, records: &[pb::WorkspaceRefusedRecord]) {
    for record in records {
        let _ = writeln!(text, "  {} {}: {}", record.kind, record.key, record.reason);
    }
}

/// How to return both boxes to the backups a join took.
const JOIN_ROLLBACK: &str = "To undo the join, restore both boxes before starting either: stop \
     Mimux and anything else holding mimux.db (check with `fuser mimux.db`), delete mimux.db-wal \
     and mimux.db-shm beside it, and copy the backup over mimux.db, in the folder that holds the \
     backups folder.";

async fn join(
    port: ConfiguredServerPort,
    host: String,
    dry_run: bool,
    json_output: bool,
) -> Result<Outcome, Error> {
    let joined = rpc::connect(port)
        .await?
        .workspace()
        .join_workspace(workspace_join_request(pb::JoinWorkspaceRequest {
            host: host.clone(),
            dry_run,
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let refused = !joined.refused.is_empty() || !joined.peer_refused.is_empty();
    let code = if refused {
        ExitCode::Conflict
    } else {
        ExitCode::Success
    };
    if json_output {
        let changes: Vec<_> = joined
            .host_changes
            .iter()
            .map(|changes| {
                json!({
                    "kind": changes.kind, "deleted": changes.deleted,
                    "replaced": changes.replaced, "kept": changes.kept,
                })
            })
            .collect();
        return Outcome::json(
            code,
            &json!({
                "host": host, "dry_run": dry_run, "joined": joined.joined,
                "host_changes": changes, "refused": refused_json(&joined.refused),
                "peer_refused": refused_json(&joined.peer_refused),
                "local_backup": joined.local_backup, "peer_backup": joined.peer_backup,
            }),
        );
    }
    let mut text = String::new();
    let _ = writeln!(
        text,
        "{} {host}: {host} {} a copy of this box's workspace and keeps only its paired devices, \
         which this box takes too.",
        if joined.joined { "Joined" } else { "Joining" },
        if joined.joined { "is now" } else { "becomes" },
    );
    write_host_changes(&mut text, &host, &joined.host_changes);
    if !joined.refused.is_empty() || !joined.peer_refused.is_empty() {
        // Only the host's adoption runs after this box took the host's devices.
        let adoption_refused = joined.peer_backup.is_some() && !joined.peer_refused.is_empty();
        let outcome = if dry_run {
            "The join would stop before changing either box".to_owned()
        } else if adoption_refused {
            format!("{host} did not change, and this box kept {host}'s devices without joining it")
        } else {
            "The join stopped before changing either box".to_owned()
        };
        let _ = writeln!(
            text,
            "{outcome}; remove or change these records, then join again:"
        );
        if !joined.refused.is_empty() {
            let _ = writeln!(text, "Refused here:");
            write_refused(&mut text, &joined.refused);
        }
        if !joined.peer_refused.is_empty() {
            let _ = writeln!(text, "Refused on {host}:");
            write_refused(&mut text, &joined.peer_refused);
        }
    }
    if let Some(backup) = &joined.local_backup {
        let _ = writeln!(text, "Backup here: {backup}");
    }
    if let Some(backup) = &joined.peer_backup {
        let _ = writeln!(text, "Backup on {host}: {backup}");
    }
    if joined.joined {
        text.push_str(JOIN_ROLLBACK);
    }
    Ok(Outcome::stdout(code, text.trim_end().to_owned()))
}

async fn adopt(
    port: ConfiguredServerPort,
    host: String,
    rehearse: bool,
    json_output: bool,
) -> Result<Outcome, Error> {
    let adopted = rpc::connect(port)
        .await?
        .workspace()
        .adopt_workspace(workspace_join_request(pb::AdoptWorkspaceRequest {
            host: host.clone(),
            rehearse,
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    // The joining box reads the report whatever this box decided, so JSON succeeds either way.
    if json_output {
        return Outcome::json(
            ExitCode::Success,
            &json!({
                "host": host, "adopted": adopted.adopted, "deleted": adopted.deleted,
                "committed": adopted.committed, "refused": refused_json(&adopted.refused),
            }),
        );
    }
    if !adopted.refused.is_empty() {
        let mut text = format!(
            "{} {host}'s workspace; this box refused these records:\n",
            if rehearse {
                "Would not adopt"
            } else {
                "Did not adopt"
            }
        );
        write_refused(&mut text, &adopted.refused);
        return Ok(Outcome::stdout(
            ExitCode::Conflict,
            text.trim_end().to_owned(),
        ));
    }
    if rehearse {
        return Ok(Outcome::success(format!(
            "Would adopt {} records from {host} and delete {} of this box's",
            adopted.adopted, adopted.deleted
        )));
    }
    Ok(Outcome::success(format!(
        "Adopted {} records from {host}, deleted {} of this box's, and joined it",
        adopted.adopted, adopted.deleted
    )))
}

async fn backup(
    port: ConfiguredServerPort,
    label: String,
    json_output: bool,
) -> Result<Outcome, Error> {
    let path = rpc::connect(port)
        .await?
        .workspace()
        .back_up_database(workspace_join_request(pb::BackUpDatabaseRequest { label }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .path;
    if json_output {
        return Outcome::json(ExitCode::Success, &json!({"path": path}));
    }
    Ok(Outcome::success(path))
}

async fn leave(port: ConfiguredServerPort, host: String) -> Result<Outcome, Error> {
    let left = rpc::connect(port)
        .await?
        .workspace()
        .leave_workspace(request(pb::LeaveWorkspaceRequest { host: host.clone() }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .left;
    Ok(Outcome::success(if left {
        format!("Left {host}; this box keeps its workspace and stops replicating {host}")
    } else {
        format!("This box does not replicate {host}")
    }))
}

fn peer_state(state: Option<&pb::workspace_peer_replication::State>) -> String {
    use pb::workspace_peer_replication::State;
    match state {
        Some(State::Synced(_)) => "synced".to_owned(),
        Some(State::Unreachable(reason)) => format!("unreachable: {reason}"),
        Some(State::Unsupported(reason)) => format!("unsupported: {reason}"),
        Some(State::Refused(reason)) => format!("refused: {reason}"),
        Some(State::Pending(_)) | None => "pending".to_owned(),
    }
}

async fn status(port: ConfiguredServerPort, json_output: bool) -> Result<Outcome, Error> {
    let report = rpc::connect(port)
        .await?
        .workspace()
        .get_workspace_replication(request(pb::GetWorkspaceReplicationRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let store = report.store.unwrap_or_default();
    if json_output {
        let peers: Vec<_> = report
            .peers
            .iter()
            .map(|peer| {
                let presence: serde_json::Map<_, _> = peer
                    .presence
                    .iter()
                    .map(|list| (list.module.clone(), json!(list.entries.len())))
                    .collect();
                json!({
                    "machine": peer.machine, "state": peer_state(peer.state.as_ref()),
                    "cursor": peer.cursor.map(|cursor| cursor.sync_rev),
                    "synced_at_unix_millis": peer.synced_at_unix_millis,
                    "presence": presence,
                })
            })
            .collect();
        let parked: Vec<_> = report
            .parked
            .iter()
            .map(|record| json!({"kind": record.kind, "key": record.key, "reason": record.reason}))
            .collect();
        return Outcome::json(
            ExitCode::Success,
            &json!({
                "machine": store.machine, "sync_rev": store.sync_rev, "peers": peers,
                "parked": parked, "tombstones": report.tombstones, "upstream": report.upstream,
            }),
        );
    }
    let mut text = format!(
        "{}: {} changes, {} tombstones\n",
        store.machine, store.sync_rev, report.tombstones
    );
    if let Some(upstream) = &report.upstream {
        let _ = writeln!(text, "upstream: {upstream}");
    }
    if report.peers.is_empty() {
        text.push_str("joined no host; `mimux workspace join <host>` makes one a copy of this box's workspace\n");
    }
    for peer in &report.peers {
        let presence: Vec<String> = peer
            .presence
            .iter()
            .map(|list| format!("{} {}", list.module, list.entries.len()))
            .collect();
        let _ = writeln!(
            text,
            "{}: {}{}",
            peer.machine,
            peer_state(peer.state.as_ref()),
            if presence.is_empty() {
                String::new()
            } else {
                format!(" (present: {})", presence.join(", "))
            }
        );
    }
    for record in &report.parked {
        let _ = writeln!(
            text,
            "waiting {} {}: {}",
            record.kind, record.key, record.reason
        );
    }
    Ok(Outcome::success(text.trim_end().to_owned()))
}

async fn watch(port: ConfiguredServerPort) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let origin = format!("http://127.0.0.1:{port}");
    let unavailable =
        |error: mimux_client::streaming::StreamError| Error::Unavailable(error.to_string());
    let connection = mimux_client::streaming::StreamConnection::connect(bootstrap, &origin)
        .await
        .map_err(unavailable)?;
    let mut stream = connection
        .open(pb::stream_open::Request::Workspace(
            watch_environment::watch_request(|name| std::env::var(name).ok()),
        ))
        .await
        .map_err(unavailable)?;
    let mut input_closed = crate::agents::input_closure();
    let mut output = tokio::io::stdout();
    let mut answered = false;
    let result = loop {
        tokio::select! {
            _ = &mut input_closed => break Ok(()),
            frame = stream.next() => {
                let Some(Ok(frame)) = frame else {
                    // A server that predates the stream closes it without a frame.
                    let reason = if answered {
                        "the server ended the workspace stream"
                    } else {
                        watch_environment::SERVER_PREDATES_MESSAGE
                    };
                    break Err(Error::Unavailable(reason.to_owned()));
                };
                answered = true;
                let length = u32::try_from(frame.len())
                    .map_err(|_| Error::Unexpected("a workspace frame is too large".to_owned()))?;
                let written = async {
                    output.write_all(&length.to_be_bytes()).await?;
                    output.write_all(&frame).await?;
                    output.flush().await
                };
                if written.await.is_err() { break Ok(()); }
            }
        }
    };
    connection.close().await;
    result.map(|()| Outcome::silent())
}
