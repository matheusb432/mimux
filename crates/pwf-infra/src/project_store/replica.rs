//! SQLite persistence of replicated registry state: the versioned entries boxes exchange, the
//! hybrid logical clock that versions this box's writes, and the peers whose first sync
//! completed. Every operation runs on the project store's connection, so that merged registry
//! rows never race the store's result cache.

use std::{
    collections::BTreeSet,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
use pwf_application::{
    ports::replica_store::{ReplicaStore, ReplicaStoreError},
    replication::{
        LocalReplica,
        local_changes::{self, VersionSource},
        merge::{self, MergeOutcome},
    },
};
use pwf_models::{change::BoxName, project::HomeDirectory, replication::HybridTimestamp};
use pwf_wire::replication::{ReplicaEntries, ReplicaState};
use sqlx::{Connection as _, Sqlite, SqlitePool, Transaction};

use super::SqliteProjectStore;

mod entries;
mod materialize;
mod values;

/// Versions this box's registry writes as `origin`, or without a box name when standalone.
#[derive(Clone)]
pub struct SqliteReplicaStore {
    projects: SqliteProjectStore,
    home: HomeDirectory,
    origin: Option<BoxName>,
}

impl SqliteReplicaStore {
    #[must_use]
    pub fn new(projects: SqliteProjectStore, home: HomeDirectory, origin: Option<BoxName>) -> Self {
        Self {
            projects,
            home,
            origin,
        }
    }
}

fn store_error(context: &'static str) -> impl FnOnce(anyhow::Error) -> ReplicaStoreError {
    move |source| ReplicaStoreError(source.context(context))
}

impl ReplicaStore for SqliteReplicaStore {
    async fn read_replica(&self) -> Result<LocalReplica, ReplicaStoreError> {
        let mut writer = self.projects.registry_writer().await;
        let connection = writer
            .connection()
            .await
            .map_err(|error| store_error("opening the registry")(error.into()))?;
        async {
            let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
            let recorded =
                record_changes(&mut transaction, &self.home, self.origin.as_ref()).await?;
            let local = read_local(&mut transaction, recorded.entries).await?;
            transaction.commit().await?;
            anyhow::Ok(local)
        }
        .await
        .map_err(store_error("reading replicated state"))
    }

    async fn record_local_changes(&self) -> Result<usize, ReplicaStoreError> {
        let mut writer = self.projects.registry_writer().await;
        let connection = writer
            .connection()
            .await
            .map_err(|error| store_error("opening the registry")(error.into()))?;
        async {
            let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
            let recorded =
                record_changes(&mut transaction, &self.home, self.origin.as_ref()).await?;
            transaction.commit().await?;
            anyhow::Ok(recorded.changes)
        }
        .await
        .map_err(store_error("versioning registry writes"))
    }

    async fn merge_replica(
        &self,
        peer: &ReplicaState,
        seed_peer: bool,
    ) -> Result<MergeOutcome, ReplicaStoreError> {
        let mut writer = self.projects.registry_writer().await;
        let connection = writer
            .connection()
            .await
            .map_err(|error| store_error("opening the registry")(error.into()))?;
        async {
            let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
            let recorded =
                record_changes(&mut transaction, &self.home, self.origin.as_ref()).await?;
            let local = read_local(&mut transaction, recorded.entries).await?;
            let first_sync = !local.first_synced_peers.contains(&peer.box_name);
            let seeding = seed_peer && first_sync && !peer.seed_pending;
            let plan = merge::plan(&local.entries, &local.task_sequences, peer, seeding);
            let registry_changed = !plan.projects.is_empty()
                || !plan.groupings.is_empty()
                || !plan.task_sequences.is_empty();
            entries::write(&mut transaction, &plan.adopted).await?;
            entries::delete(&mut transaction, &plan.dropped).await?;
            materialize::apply(&mut transaction, &plan).await?;
            observe_clock(&mut transaction, peer).await?;
            if registry_changed {
                // Repairs and cascades become this box's writes, versioned after the peer's.
                record_changes(&mut transaction, &self.home, self.origin.as_ref()).await?;
            }
            let completes_first_sync = first_sync && !(seed_peer && peer.seed_pending);
            if completes_first_sync {
                let box_name = peer.box_name.as_ref();
                sqlx::query!(
                    "INSERT INTO replica_peers (box_name) VALUES (?) ON CONFLICT DO NOTHING",
                    box_name,
                )
                .execute(&mut *transaction)
                .await?;
            }
            transaction.commit().await?;
            anyhow::Ok(MergeOutcome {
                adopted: plan.adopted.len(),
                dropped: plan.dropped.len(),
                raised_task_sequences: plan.task_sequences.len(),
                registry_changed,
                rejected_projects: plan.rejected_projects,
                repairs: plan.repairs,
                seeded: seeding,
                first_sync: completes_first_sync,
            })
        }
        .await
        .map_err(store_error("merging a peer's replicated state"))
    }
}

/// Lists the peers whose first sync completed, for read-only diagnostics.
pub async fn first_synced_peers(pool: &SqlitePool) -> anyhow::Result<BTreeSet<BoxName>> {
    let mut connection = pool.acquire().await?;
    read_first_synced_peers(&mut connection).await
}

async fn read_first_synced_peers(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<BTreeSet<BoxName>> {
    sqlx::query_scalar!(r#"SELECT box_name AS "box_name!" FROM replica_peers"#)
        .fetch_all(connection)
        .await?
        .into_iter()
        .map(|name| {
            BoxName::try_new(&name).with_context(|| format!("stored peer {name:?} is invalid"))
        })
        .collect()
}

async fn read_local(
    transaction: &mut Transaction<'_, Sqlite>,
    entries: ReplicaEntries,
) -> anyhow::Result<LocalReplica> {
    Ok(LocalReplica {
        entries,
        task_sequences: values::read_task_sequences(transaction).await?,
        first_synced_peers: read_first_synced_peers(transaction).await?,
    })
}

struct RecordedReplica {
    changes: usize,
    entries: ReplicaEntries,
}

/// Versions every difference between the registry tables and the recorded entries, after a
/// one-time legacy baseline of the rows that predate replication.
async fn record_changes(
    transaction: &mut Transaction<'_, Sqlite>,
    home: &HomeDirectory,
    origin: Option<&BoxName>,
) -> anyhow::Result<RecordedReplica> {
    let clock = sqlx::query!(
        r#"SELECT reading AS "reading!", baseline_recorded AS "baseline_recorded!: bool"
        FROM replica_clock WHERE id = 1"#
    )
    .fetch_one(&mut **transaction)
    .await?;
    let values = values::read(transaction, home).await?;
    let mut recorded = entries::read(transaction).await?;
    let changes = local_changes::record(
        &values,
        &recorded,
        VersionSource {
            clock: HybridTimestamp::new(u64::try_from(clock.reading)?),
            wall_ms: wall_ms(),
            origin,
            baseline: !clock.baseline_recorded,
        },
    );
    entries::write(transaction, &changes.entries).await?;
    let reading = i64::try_from(changes.clock.get())?;
    sqlx::query!(
        "UPDATE replica_clock SET reading = MAX(reading, ?), baseline_recorded = 1 WHERE id = 1",
        reading,
    )
    .execute(&mut **transaction)
    .await?;
    let changes_count = changes.entries.len();
    recorded.projects.extend(changes.entries.projects);
    recorded
        .project_pauses
        .extend(changes.entries.project_pauses);
    recorded
        .project_snapshots
        .extend(changes.entries.project_snapshots);
    recorded
        .project_landings
        .extend(changes.entries.project_landings);
    recorded.task_groups.extend(changes.entries.task_groups);
    recorded
        .task_group_members
        .extend(changes.entries.task_group_members);
    recorded
        .task_fold_choices
        .extend(changes.entries.task_fold_choices);
    Ok(RecordedReplica {
        changes: changes_count,
        entries: recorded,
    })
}

/// Advances the clock past every version the peer sent, so that writes made after this merge
/// supersede everything it brought.
async fn observe_clock(
    transaction: &mut Transaction<'_, Sqlite>,
    peer: &ReplicaState,
) -> anyhow::Result<()> {
    let entries = &peer.entries;
    let latest = entries
        .projects
        .values()
        .map(|entry| entry.version.timestamp())
        .chain(
            entries
                .project_pauses
                .values()
                .map(|entry| entry.version.timestamp()),
        )
        .chain(
            entries
                .project_snapshots
                .values()
                .map(|entry| entry.version.timestamp()),
        )
        .chain(
            entries
                .project_landings
                .values()
                .map(|entry| entry.version.timestamp()),
        )
        .chain(
            entries
                .task_groups
                .values()
                .map(|entry| entry.version.timestamp()),
        )
        .chain(
            entries
                .task_group_members
                .values()
                .map(|entry| entry.version.timestamp()),
        )
        .chain(
            entries
                .task_fold_choices
                .values()
                .map(|entry| entry.version.timestamp()),
        )
        .max()
        .unwrap_or(HybridTimestamp::LEGACY);
    let reading = i64::try_from(latest.get())?;
    sqlx::query!(
        "UPDATE replica_clock SET reading = MAX(reading, ?) WHERE id = 1",
        reading,
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests;
