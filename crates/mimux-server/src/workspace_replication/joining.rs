//! Joins two boxes once through the replica layer: the other box becomes a copy of the joining
//! box's records of every module, keeping only its records of union kinds, such as its paired
//! devices, which the joining box takes too, after both databases are backed up; then each joins
//! the other.

use std::time::Duration;

use anyhow::Context as _;
use mimux_infra::ssh::SshWorkspaceObserver;
use mimux_models::{MachineName, RemoteHost};
use mimux_replica_application::{
    add_union_records::{self, AddUnionRecords},
    adopt_replica_records::{self, AdoptReplicaRecords},
    get_replica_peers::{self, GetReplicaPeers},
    get_replica_store::{self, GetReplicaStore},
    join_replica_peer::{self, JoinReplicaPeer},
    leave_replica_peer::{self, LeaveReplicaPeer},
    list_replica_records::{self, ListReplicaRecords},
    plan_replica_join::{self, PlanReplicaJoin},
    ports::JoinKindReport,
};
use mimux_replica_models::{
    RecordEnvelope, RecordKindName, RecordName, ReplicaAnnouncement, ReplicaApplyRefusal,
    ReplicaSyncRevision,
};
use mimux_wire::pb;
use prost::Message as _;

use super::{WorkspaceReplication, now_replica_wall_time, publish_kinds, record_kinds};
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
    pub(crate) host_kinds: std::collections::BTreeMap<RecordKindName, JoinKindReport>,
    /// The host's records of union kinds this box refused, after which neither box changed.
    pub(crate) refused: Vec<(RecordName, ReplicaApplyRefusal)>,
    /// The writes the host refused, after which it did not change.
    pub(crate) peer_refused: Vec<PeerRefusal>,
    pub(crate) local_backup: Option<String>,
    pub(crate) peer_backup: Option<String>,
    pub(crate) joined: bool,
}

pub(crate) struct Adopted {
    pub(crate) adopted: usize,
    pub(crate) deleted: usize,
    pub(crate) refused: Vec<(RecordName, ReplicaApplyRefusal)>,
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
    Ok(get_replica_peers::execute(GetReplicaPeers, &state.db)
        .await?
        .iter()
        .any(|joined| joined.machine == *peer))
}

/// Every record this box holds.
async fn held_records(state: &AppState) -> anyhow::Result<Vec<RecordEnvelope>> {
    let through = get_replica_store::execute(GetReplicaStore, &state.db)
        .await?
        .sync_rev;
    let kinds = record_kinds(&state.db)?;
    let mut records = Vec::new();
    let mut after = ReplicaSyncRevision::default();
    while after < through {
        let page =
            list_replica_records::execute(ListReplicaRecords { after, through }, &state.db, &kinds)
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
) -> Result<Vec<RecordEnvelope>, JoinError> {
    let pull = async {
        let mut observer = state
            .remote_hosts
            .client
            .watch_workspace(host, None, None)
            .map_err(JoinError::Unexpected)?;
        let announcement = match next_response(&mut observer).await? {
            pb::watch_workspace_response::Response::Announcement(announcement) => {
                ReplicaAnnouncement::try_from(announcement)
                    .context("reading the peer's announcement")?
            }
            pb::watch_workspace_response::Response::Records(_)
            | pb::watch_workspace_response::Response::Presence(_) => {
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
        if !announcement.readable() {
            return Err(JoinError::Peer(format!(
                "{host} streams records in format {} and this Mimux reads another; update both \
                 boxes to one build before joining",
                announcement.format.get()
            )));
        }
        let mut records = Vec::new();
        let mut through = ReplicaSyncRevision::default();
        while through < announcement.sync_rev {
            let page = match next_response(&mut observer).await? {
                pb::watch_workspace_response::Response::Records(page) => page,
                pb::watch_workspace_response::Response::Presence(_) => continue,
                pb::watch_workspace_response::Response::Announcement(_) => {
                    return Err(JoinError::Peer(format!("{host} announced itself twice")));
                }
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
    let seconds = now_replica_wall_time().unix_millis() / 1000;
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
        let kinds = record_kinds(&state.db)?;
        let plan = plan_replica_join::execute(
            PlanReplicaJoin {
                source: &held,
                copy: &peer_records,
            },
            &kinds,
        )?;
        let rehearsal = add_union_records::execute(
            AddUnionRecords {
                records: plan.union_records.clone(),
                rehearse: true,
            },
            &state.db,
            &kinds,
        )
        .await?;
        let peer_rehearsal = peer_adoption(state, &remote, true).await?;
        let mut joined = Joined {
            host_kinds: plan.report,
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
        let added = add_union_records::execute(
            AddUnionRecords {
                records: plan.union_records,
                rehearse: false,
            },
            &state.db,
            &kinds,
        )
        .await?;
        if !added.committed {
            joined.refused = added.refused;
            return Ok(joined);
        }
        publish_kinds(state, security, &added.applied).await;
        self.refresh(&state.db).await;
        let adoption = peer_adoption(state, &remote, false).await?;
        joined.peer_refused = adoption.refused;
        if !adoption.committed {
            return Ok(joined);
        }
        join_replica_peer::execute(
            JoinReplicaPeer {
                peer,
                now: now_replica_wall_time(),
            },
            &state.db,
        )
        .await?;
        joined.joined = true;
        self.peers_changed();
        Ok(joined)
    }

    /// Makes this box a copy of `host`'s records, keeping only its records of union kinds, such
    /// as its paired devices, then joins it; a rehearsal only finds what this box would refuse.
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
        let adopted = adopt_replica_records::execute(
            AdoptReplicaRecords {
                peer,
                peer_records,
                held_records: held,
                rehearse,
                now: now_replica_wall_time(),
            },
            &state.db,
            &record_kinds(&state.db)?,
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
        let left = leave_replica_peer::execute(LeaveReplicaPeer { peer }, &state.db).await?;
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
