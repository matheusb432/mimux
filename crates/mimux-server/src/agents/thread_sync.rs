//! Replicates agent threads between hosts: the rows this host's watchers send replicating
//! observers, and the merge of the rows its own observers pull.

use anyhow::Context as _;
use mimux_application::agents::{
    agent_thread_store::AgentSyncRevisionRange,
    get_agent_sync_cursor::{self, GetAgentSyncCursor},
    list_agent_sync_rows::{self, ListAgentSyncRows},
    merge_agent_sync_rows::{self, MergeAgentSyncRows},
};
use mimux_models::{
    RemoteHost,
    agents::{
        AgentHostName, AgentStoreIncarnation, AgentSyncAnnouncement, AgentSyncCursor,
        AgentSyncRevision, AgentSyncRows, AgentThreadKey, AgentThreadOwnership,
    },
};
use tokio::sync::watch;

use super::{AgentMonitor, persistence::AgentThreadsWriter};

/// Why an observer refuses a host's rows.
#[derive(Debug, thiserror::Error)]
pub(super) enum AgentSyncRefusal {
    #[error(
        "{dialed} announces itself as {announced}; its `[remote] name` must be the name this \
         machine dials it by"
    )]
    OtherName {
        dialed: AgentHostName,
        announced: AgentHostName,
    },
}

impl AgentMonitor {
    fn replication(&self) -> anyhow::Result<&AgentThreadsWriter> {
        self.0
            .writer
            .as_ref()
            .context("this server stores no agent threads")
    }

    /// Whether this host replicates `host`'s threads: it stores its own, and `host` is not
    /// its own name.
    pub(super) fn replicates(&self, host: &RemoteHost) -> bool {
        self.0
            .writer
            .as_ref()
            .is_some_and(|writer| writer.host != AgentHostName::from(host.clone()))
    }

    /// What this host tells a replicating observer first, and the last sync revision its stored
    /// rows took, which moves once each batch commits, or `None` when it stores no threads. A
    /// replication watcher reads the host's rows after its cursor whenever the revision moves.
    pub(crate) fn sync_source(
        &self,
    ) -> Option<(AgentSyncAnnouncement, watch::Receiver<AgentSyncRevision>)> {
        let writer = self.0.writer.as_ref()?;
        let committed = writer.committed();
        let announcement = AgentSyncAnnouncement {
            host: writer.host.clone(),
            incarnation: writer.incarnation,
            sync_rev: *committed.borrow(),
        };
        Some((announcement, committed))
    }

    /// A page of this host's own rows within `range`.
    pub(crate) async fn own_sync_rows(
        &self,
        range: AgentSyncRevisionRange,
    ) -> anyhow::Result<AgentSyncRows> {
        let writer = self.replication()?;
        list_agent_sync_rows::execute(
            ListAgentSyncRows {
                host: writer.host.clone(),
                range,
            },
            &writer.db,
        )
        .await
    }

    /// Where this host's last pull of `peer`'s rows stopped.
    pub(super) async fn sync_cursor(
        &self,
        peer: &RemoteHost,
    ) -> anyhow::Result<Option<AgentSyncCursor>> {
        let writer = self.replication()?;
        get_agent_sync_cursor::execute(
            GetAgentSyncCursor {
                peer: peer.clone().into(),
            },
            &writer.db,
        )
        .await
    }

    /// Merges rows `peer` sent from its store in `incarnation`, then lets go of the threads
    /// whose rows the peer's claims took from this host.
    pub(super) async fn merge_sync_rows(
        &self,
        peer: &RemoteHost,
        incarnation: AgentStoreIncarnation,
        rows: AgentSyncRows,
    ) -> anyhow::Result<()> {
        let writer = self.replication()?;
        let merged = merge_agent_sync_rows::execute(
            MergeAgentSyncRows {
                host: writer.host.clone(),
                peer: peer.clone().into(),
                incarnation,
                rows,
                synced_at: super::now(),
            },
            &writer.db,
        )
        .await?;
        if merged.rejected > 0 {
            tracing::warn!(
                %peer,
                rejected = merged.rejected,
                "a peer sent agent rows it does not own"
            );
        }
        if !merged.taken.is_empty() {
            self.yield_claimed(writer, &merged.taken);
        }
        if merged.changed {
            self.0.history_stale.notify_one();
        }
        Ok(())
    }

    /// Lets go of the threads whose rows other hosts' claims took, where a claim outranks the
    /// epoch the registry holds a thread at, and publishes the agents that left.
    pub(super) fn yield_threads(
        &self,
        host: &AgentHostName,
        claims: &[(AgentThreadKey, AgentThreadOwnership)],
    ) {
        let mut state = self.lock();
        let mut left = false;
        for (thread, claim) in claims {
            left |= state.registry.yield_to(thread, claim, host);
        }
        if left {
            self.publish(&state);
        }
    }
}

/// The incarnation of `dialed`'s store whose rows follow its announcement, unless it names
/// another host.
pub(super) fn accept_announcement(
    dialed: &RemoteHost,
    announcement: AgentSyncAnnouncement,
) -> Result<AgentStoreIncarnation, AgentSyncRefusal> {
    let dialed = AgentHostName::from(dialed.clone());
    if announcement.host != dialed {
        return Err(AgentSyncRefusal::OtherName {
            dialed,
            announced: announcement.host,
        });
    }
    Ok(announcement.incarnation)
}
