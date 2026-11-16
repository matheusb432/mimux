//! Joins two boxes' workspaces once: the other box becomes a copy of the joining box's workspace,
//! keeping only its paired devices, which the joining box takes too, after both databases are
//! backed up; then each joins the other.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::workspace::{
    add_workspace_devices::{self, AddWorkspaceDevices},
    adopt_workspace::{self, AdoptWorkspace},
    get_workspace_peers::{self, GetWorkspacePeers},
    get_workspace_store::{self, GetWorkspaceStore},
    join_workspace_peer::{self, JoinWorkspacePeer},
    leave_workspace_peer::{self, LeaveWorkspacePeer},
    list_workspace_records::{self, ListWorkspaceRecords},
    workspace_store::WorkspaceApplyRefusal,
};
use mimux_infra::ssh::SshWorkspaceObserver;
use mimux_models::{
    MachineName, RemoteHost,
    workspace::{
        WorkspaceAnnouncement, WorkspaceRecord, WorkspaceRecordId, WorkspaceRecordKind,
        WorkspaceReplacementKind, WorkspaceSyncRevision, replace_workspace,
    },
};
use mimux_wire::pb;
use prost::Message as _;

use super::{WorkspaceReplication, now_unix_millis, publish_kinds};
use crate::{connections::ConnectionSecurity, state::AppState};

/// Bounds pulling a peer's whole workspace.
const PULL_DURATION_MAX: Duration = Duration::from_mins(2);
/// Bounds the peer's backup.
const BACKUP_DURATION_MAX: Duration = Duration::from_mins(2);
/// Bounds the peer's adoption or its rehearsal, each of which pulls this box's whole workspace and
/// applies it.
const ADOPT_DURATION_MAX: Duration = Duration::from_mins(5);

/// Why a join or adoption failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum JoinError {
    #[error("{0} is not a configured host")]
    UnknownHost(String),
    #[error("this box already replicates {0}; leave it first to join it again")]
    AlreadyJoined(MachineName),
    #[error("{0}")]
    Peer(String),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// What a join does to the host's workspace, what either box refused, and the backups.
#[derive(Debug, Default)]
pub(crate) struct Joined {
    /// What the host loses and keeps, by kind.
    pub(crate) host_kinds:
        std::collections::BTreeMap<WorkspaceRecordKind, WorkspaceReplacementKind>,
    /// The host's devices this box refused, after which neither box changed.
    pub(crate) refused: Vec<(WorkspaceRecordId, WorkspaceApplyRefusal)>,
    /// The writes the host refused, after which it did not change.
    pub(crate) peer_refused: Vec<PeerRefusal>,
    pub(crate) local_backup: Option<String>,
    pub(crate) peer_backup: Option<String>,
    pub(crate) joined: bool,
}

pub(crate) struct Adopted {
    pub(crate) adopted: usize,
    pub(crate) deleted: usize,
    pub(crate) refused: Vec<(WorkspaceRecordId, WorkspaceApplyRefusal)>,
    pub(crate) committed: bool,
}

/// A record the host refused, as its `mimux workspace adopt --json` reports it.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct PeerRefusal {
    pub(crate) kind: String,
    pub(crate) key: String,
    pub(crate) reason: String,
}

/// What the host's `mimux workspace adopt --json` reported.
#[derive(Debug, serde::Deserialize)]
struct PeerAdoption {
    #[serde(default)]
    refused: Vec<PeerRefusal>,
    committed: bool,
}

impl PeerAdoption {
    fn read(output: &str) -> anyhow::Result<Self> {
        serde_json::from_str(output.trim()).context("the adoption report is not JSON")
    }
}

fn configured(state: &AppState, host: &str) -> Result<(MachineName, RemoteHost), JoinError> {
    let remote = state
        .remote_hosts
        .configured()
        .iter()
        .find(|configured| configured.as_ref() == host)
        .cloned()
        .ok_or_else(|| JoinError::UnknownHost(host.to_owned()))?;
    let machine = MachineName::try_new(host.to_owned())
        .map_err(|_| JoinError::UnknownHost(host.to_owned()))?;
    Ok((machine, remote))
}

async fn joined(state: &AppState, peer: &MachineName) -> anyhow::Result<bool> {
    let mut connection = state.database.acquire().await?;
    Ok(
        get_workspace_peers::execute(GetWorkspacePeers, &mut connection)
            .await?
            .iter()
            .any(|joined| joined.machine == *peer),
    )
}

/// Every record this box holds.
async fn held_records(state: &AppState) -> anyhow::Result<Vec<WorkspaceRecord>> {
    let mut connection = state.database.acquire().await?;
    let through = get_workspace_store::execute(GetWorkspaceStore, &mut connection)
        .await?
        .sync_rev;
    let mut records = Vec::new();
    let mut after = WorkspaceSyncRevision::default();
    while after < through {
        let page = list_workspace_records::execute(
            ListWorkspaceRecords { after, through },
            &mut connection,
        )
        .await?;
        after = page.through();
        records.extend(page.into_records());
    }
    Ok(records)
}

async fn next_response(
    observer: &mut SshWorkspaceObserver,
) -> Result<pb::watch_workspace_response::Response, JoinError> {
    let frame = observer
        .next_frame()
        .await
        .map_err(|end| JoinError::Peer(end.to_string()))?;
    pb::WatchWorkspaceResponse::decode(frame.as_slice())
        .context("decoding a workspace frame")?
        .response
        .context("an empty workspace response")
        .map_err(JoinError::Unexpected)
}

/// Every record `host` holds, pulled through its own Mimux from the start.
async fn pulled_records(
    state: &AppState,
    peer: &MachineName,
    host: &RemoteHost,
) -> Result<Vec<WorkspaceRecord>, JoinError> {
    let pull = async {
        let mut observer = state
            .remote_hosts
            .client
            .watch_workspace(host, None)
            .map_err(JoinError::Unexpected)?;
        let announcement = match next_response(&mut observer).await? {
            pb::watch_workspace_response::Response::Announcement(announcement) => {
                WorkspaceAnnouncement::try_from(announcement)
                    .context("reading the peer's announcement")?
            }
            pb::watch_workspace_response::Response::Records(_) => {
                return Err(JoinError::Peer(format!(
                    "{host} sent records before announcing itself"
                )));
            }
        };
        if announcement.machine != *peer {
            return Err(JoinError::Peer(format!(
                "{host} announces itself as {}; its `[remote] name` must be the name this machine \
                 dials it by",
                announcement.machine
            )));
        }
        let mut records = Vec::new();
        let mut through = WorkspaceSyncRevision::default();
        while through < announcement.sync_rev {
            let pb::watch_workspace_response::Response::Records(page) =
                next_response(&mut observer).await?
            else {
                return Err(JoinError::Peer(format!("{host} announced itself twice")));
            };
            let page = mimux_wire::decode_workspace_records(page)
                .map_err(|error| JoinError::Peer(format!("reading {host}'s records: {error}")))?;
            through = page.through();
            records.extend(page.into_records());
        }
        Ok(records)
    };
    tokio::time::timeout(PULL_DURATION_MAX, pull)
        .await
        .map_err(|_| JoinError::Peer(format!("{host} did not send its workspace in time")))?
}

async fn backup(state: &AppState, label: &str) -> anyhow::Result<String> {
    let seconds = now_unix_millis() / 1000;
    mimux_infra::workspace::backup_database(&state.database, label, seconds)
        .await
        .map(|path| path.display().to_string())
}

impl WorkspaceReplication {
    pub(crate) async fn back_up(&self, state: &AppState, label: &str) -> anyhow::Result<String> {
        backup(state, label).await
    }

    /// Makes `host` a copy of this box's workspace, keeping only its paired devices, which this
    /// box takes too. Both boxes first rehearse their writes and undo them: a dry run reports
    /// what the host loses and keeps and what either box would refuse, and a join stops there
    /// when anything is refused. Otherwise both databases are backed up, this box adds the
    /// host's devices, and `host` adopts this box's workspace; when `host` refuses a write, it
    /// does not change and this box does not join it.
    pub(crate) async fn join(
        &self,
        state: &AppState,
        security: &ConnectionSecurity,
        host: &str,
        dry_run: bool,
    ) -> Result<Joined, JoinError> {
        let (peer, remote) = configured(state, host)?;
        if joined(state, &peer).await? {
            return Err(JoinError::AlreadyJoined(peer));
        }
        let peer_records = pulled_records(state, &peer, &remote).await?;
        let held = held_records(state).await?;
        let replacement = replace_workspace(&held, &peer_records);
        let rehearsal = add_workspace_devices::execute(
            AddWorkspaceDevices {
                devices: replacement.devices.clone(),
                rehearse: true,
            },
            &state.db,
        )
        .await?;
        let peer_rehearsal = peer_adoption(state, &remote, true).await?;
        let mut joined = Joined {
            host_kinds: replacement.kinds,
            refused: rehearsal.refused,
            peer_refused: peer_rehearsal.refused,
            ..Joined::default()
        };
        if dry_run || !joined.refused.is_empty() || !joined.peer_refused.is_empty() {
            return Ok(joined);
        }
        joined.local_backup = Some(backup(state, "before-join").await?);
        let peer_backup = state
            .remote_hosts
            .client
            .run_workspace_command(
                &remote,
                &["backup", "--label", "before-join", "--json"],
                BACKUP_DURATION_MAX,
            )
            .await
            .map_err(|end| JoinError::Peer(format!("backing up {host}: {end}")))?;
        joined.peer_backup = Some(backup_path(&peer_backup));
        let added = add_workspace_devices::execute(
            AddWorkspaceDevices {
                devices: replacement.devices,
                rehearse: false,
            },
            &state.db,
        )
        .await?;
        if !added.committed {
            joined.refused = added.refused;
            return Ok(joined);
        }
        let added: Vec<_> = added
            .applied
            .into_iter()
            .map(|applied| (WorkspaceRecordKind::PairedDevice, applied))
            .collect();
        publish_kinds(state, security, &added).await;
        self.refresh(&state.database).await;
        let adoption = peer_adoption(state, &remote, false).await?;
        joined.peer_refused = adoption.refused;
        if !adoption.committed {
            return Ok(joined);
        }
        join_workspace_peer::execute(
            JoinWorkspacePeer {
                peer,
                now_unix_millis: now_unix_millis(),
            },
            &state.db,
        )
        .await?;
        joined.joined = true;
        self.peers_changed();
        Ok(joined)
    }

    /// Makes this box a copy of `host`'s workspace, keeping only its paired devices, then joins
    /// it; a rehearsal only finds what this box would refuse.
    pub(crate) async fn adopt(
        &self,
        state: &AppState,
        security: &ConnectionSecurity,
        host: &str,
        rehearse: bool,
    ) -> Result<Adopted, JoinError> {
        let (peer, remote) = configured(state, host)?;
        let peer_records = pulled_records(state, &peer, &remote).await?;
        let held = held_records(state).await?;
        let adopted = adopt_workspace::execute(
            AdoptWorkspace {
                peer,
                peer_records,
                held_records: held,
                rehearse,
                now_unix_millis: now_unix_millis(),
            },
            &state.db,
        )
        .await?;
        if adopted.committed {
            publish_kinds(state, security, &adopted.applied).await;
            self.observe(adopted.sync_rev);
            self.peers_changed();
        }
        Ok(Adopted {
            adopted: adopted.applied.len() - adopted.deleted,
            deleted: adopted.deleted,
            refused: adopted.refused,
            committed: adopted.committed,
        })
    }

    /// Stops replicating `host` on this box only.
    pub(crate) async fn leave(&self, state: &AppState, host: &str) -> Result<bool, JoinError> {
        let peer = MachineName::try_new(host.to_owned())
            .map_err(|_| JoinError::UnknownHost(host.to_owned()))?;
        let mut connection = state
            .database
            .acquire()
            .await
            .context("leaving a workspace peer")?;
        let left =
            leave_workspace_peer::execute(LeaveWorkspacePeer { peer }, &mut connection).await?;
        self.peers_changed();
        Ok(left)
    }
}

/// Has `host` adopt this box's workspace through `mimux workspace adopt`, or only rehearse it.
async fn peer_adoption(
    state: &AppState,
    remote: &RemoteHost,
    rehearse: bool,
) -> Result<PeerAdoption, JoinError> {
    let local = state.local_machine.to_string();
    let mut arguments = vec!["adopt", local.as_str(), "--json"];
    if rehearse {
        arguments.push("--rehearse");
    }
    let adoption = state
        .remote_hosts
        .client
        .run_workspace_command(remote, &arguments, ADOPT_DURATION_MAX)
        .await
        .map_err(|end| JoinError::Peer(format!("{remote} did not adopt this workspace: {end}")))?;
    PeerAdoption::read(&adoption)
        .map_err(|error| JoinError::Peer(format!("reading {remote}'s adoption: {error:#}")))
}

/// The path `mimux workspace backup --json` reports, or its whole output when it reports none.
fn backup_path(output: &str) -> String {
    serde_json::from_str::<serde_json::Value>(output)
        .ok()
        .and_then(|report| report.get("path")?.as_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| output.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_adoption_report_reads_what_it_refused() {
        let adoption = PeerAdoption::read(
            r#"{"host": "tower", "adopted": 3, "committed": false,
                "refused": [{"kind": "project", "key": "QQ", "reason": "it clashes"}]}"#,
        )
        .unwrap();
        assert!(!adoption.committed);
        assert_eq!(
            adoption
                .refused
                .iter()
                .map(|refusal| (
                    refusal.kind.as_str(),
                    refusal.key.as_str(),
                    refusal.reason.as_str()
                ))
                .collect::<Vec<_>>(),
            [("project", "QQ", "it clashes")]
        );
        assert!(PeerAdoption::read("Adopted 3 records").is_err());
    }
}
