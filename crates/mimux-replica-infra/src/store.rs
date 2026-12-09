use anyhow::Context as _;
use mimux_replica_application::ports::{
    ParkedRecord, ReplicaConnection, ReplicaPeer, ReplicaStore, ReplicaStoreIdentity, StoredRecord,
};
use mimux_replica_models::{
    EncodedRecordValue, MachineName, RecordName, ReplicaCursor, ReplicaHlc,
    ReplicaStoreIncarnation, ReplicaSyncRevision, ReplicaVersion, ReplicaWallTime,
};
use sqlx::{Row as _, SqliteConnection, sqlite::SqliteRow};

pub struct SqliteReplicaStore;

/// SQLite stores integers signed, so an incarnation keeps its bits as an `i64`.
const fn encode_incarnation(incarnation: ReplicaStoreIncarnation) -> i64 {
    i64::from_ne_bytes(incarnation.get().to_ne_bytes())
}

const fn decode_incarnation(stored: i64) -> ReplicaStoreIncarnation {
    ReplicaStoreIncarnation::new(u64::from_ne_bytes(stored.to_ne_bytes()))
}

fn decode_sync_rev(stored: i64) -> anyhow::Result<ReplicaSyncRevision> {
    u64::try_from(stored)
        .map(ReplicaSyncRevision::new)
        .context("decoding a stored replica sync revision")
}

fn encode_sync_rev(sync_rev: ReplicaSyncRevision) -> anyhow::Result<i64> {
    i64::try_from(sync_rev.get()).context("encoding a replica sync revision")
}

fn decode_name(row: &SqliteRow) -> anyhow::Result<RecordName> {
    RecordName::try_from_parts(row.try_get("kind")?, row.try_get("key")?)
        .context("decoding a stored record name")
}

fn decode_version(row: &SqliteRow) -> anyhow::Result<ReplicaVersion> {
    Ok(ReplicaVersion {
        hlc: ReplicaHlc::new(row.try_get("version_hlc")?),
        machine: MachineName::try_new(row.try_get("version_machine")?)
            .context("decoding a record's version machine")?,
    })
}

fn decode_stored(row: &SqliteRow) -> anyhow::Result<StoredRecord> {
    Ok(StoredRecord {
        name: decode_name(row)?,
        version: decode_version(row)?,
        sync_rev: decode_sync_rev(row.try_get("sync_rev")?)?,
        deleted: row.try_get("deleted")?,
    })
}

async fn set_applying(connection: &mut SqliteConnection, applying: bool) -> anyhow::Result<()> {
    sqlx::query("UPDATE replica_store SET applying = ?1")
        .bind(applying)
        .execute(connection)
        .await
        .context("switching the replica store's stamping")?;
    Ok(())
}

async fn touch(
    connection: &mut SqliteConnection,
    name: &RecordName,
    deleted: bool,
) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO replica_touch (kind, key, deleted) VALUES (?1, ?2, ?3)")
        .bind(name.kind.as_str())
        .bind(name.key.as_str())
        .bind(deleted)
        .execute(connection)
        .await
        .context("stamping a replica record")?;
    Ok(())
}

impl ReplicaStore for SqliteReplicaStore {
    async fn identity<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Option<ReplicaStoreIdentity>> {
        let row = sqlx::query(
            "SELECT local_machine.name, replica_store.incarnation, replica_store.sync_rev \
             FROM replica_store, local_machine",
        )
        .fetch_optional(connection.sqlite())
        .await
        .context("reading the replica store's identity")?;
        row.map(|row| {
            Ok(ReplicaStoreIdentity {
                machine: MachineName::try_new(row.try_get("name")?)
                    .context("decoding this machine's recorded name")?,
                incarnation: decode_incarnation(row.try_get("incarnation")?),
                sync_rev: decode_sync_rev(row.try_get("sync_rev")?)?,
            })
        })
        .transpose()
    }

    async fn start<C: ReplicaConnection>(
        &self,
        fresh_incarnation: ReplicaStoreIncarnation,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        let connection = connection.sqlite();
        let local_machine_named =
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM local_machine)")
                .fetch_one(&mut *connection)
                .await
                .context("checking this machine's recorded name")?;
        anyhow::ensure!(
            local_machine_named,
            "the replica store opens only once this machine's name is recorded"
        );
        sqlx::query(
            "INSERT INTO replica_store (replica_store_id, incarnation, sync_rev, clock_hlc) \
             SELECT 1, ?1, \
                 ifnull((SELECT max(sync_rev) FROM replica_record), 0), \
                 ifnull((SELECT max(version_hlc) FROM replica_record), 0) \
             WHERE NOT EXISTS (SELECT 1 FROM replica_store)",
        )
        .bind(encode_incarnation(fresh_incarnation))
        .execute(connection)
        .await
        .context("starting the replica store")?;
        Ok(())
    }

    async fn restamp_marked<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<bool> {
        sqlx::query_scalar("SELECT restamp = 1 FROM replica_store")
            .fetch_one(connection.sqlite())
            .await
            .context("reading the replica store's restamp mark")
    }

    async fn clear_restamp<C: ReplicaConnection>(&self, connection: &mut C) -> anyhow::Result<()> {
        sqlx::query("UPDATE replica_store SET restamp = 0 WHERE restamp = 1")
            .execute(connection.sqlite())
            .await
            .context("clearing the replica store's restamp mark")?;
        Ok(())
    }

    async fn records<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Vec<StoredRecord>> {
        sqlx::query(
            "SELECT kind, key, version_hlc, version_machine, sync_rev, deleted FROM replica_record \
             ORDER BY sync_rev",
        )
        .fetch_all(connection.sqlite())
        .await
        .context("reading the replica records")?
        .iter()
        .map(decode_stored)
        .collect()
    }

    async fn changed_records<C: ReplicaConnection>(
        &self,
        after: ReplicaSyncRevision,
        through: ReplicaSyncRevision,
        limit: usize,
        connection: &mut C,
    ) -> anyhow::Result<Vec<StoredRecord>> {
        sqlx::query(
            "SELECT kind, key, version_hlc, version_machine, sync_rev, deleted FROM replica_record \
             WHERE sync_rev > ?1 AND sync_rev <= ?2 ORDER BY sync_rev LIMIT ?3",
        )
        .bind(encode_sync_rev(after)?)
        .bind(encode_sync_rev(through)?)
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .fetch_all(connection.sqlite())
        .await
        .context("reading changed replica records")?
        .iter()
        .map(decode_stored)
        .collect()
    }

    async fn begin_applying<C: ReplicaConnection>(&self, connection: &mut C) -> anyhow::Result<()> {
        set_applying(connection.sqlite(), true).await
    }

    async fn end_applying<C: ReplicaConnection>(&self, connection: &mut C) -> anyhow::Result<()> {
        set_applying(connection.sqlite(), false).await
    }

    async fn record_version<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<Option<ReplicaVersion>> {
        sqlx::query(
            "SELECT version_hlc, version_machine FROM replica_record WHERE kind = ?1 AND key = ?2",
        )
        .bind(name.kind.as_str())
        .bind(name.key.as_str())
        .fetch_optional(connection.sqlite())
        .await
        .context("reading a replica record's version")?
        .as_ref()
        .map(decode_version)
        .transpose()
    }

    async fn put_record_version<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        version: &ReplicaVersion,
        deleted: bool,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        let connection = connection.sqlite();
        sqlx::query("UPDATE replica_store SET sync_rev = sync_rev + 1")
            .execute(&mut *connection)
            .await
            .context("advancing the replica change sequence")?;
        sqlx::query(
            "INSERT INTO replica_record \
             (kind, key, version_hlc, version_machine, sync_rev, deleted) \
             SELECT ?1, ?2, ?3, ?4, sync_rev, ?5 FROM replica_store WHERE true \
             ON CONFLICT (kind, key) DO UPDATE SET \
                 version_hlc = excluded.version_hlc, \
                 version_machine = excluded.version_machine, \
                 sync_rev = excluded.sync_rev, \
                 deleted = excluded.deleted",
        )
        .bind(name.kind.as_str())
        .bind(name.key.as_str())
        .bind(version.hlc.get())
        .bind(version.machine.as_ref())
        .bind(deleted)
        .execute(connection)
        .await
        .context("storing a replica record's version")?;
        Ok(())
    }

    async fn stamp<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        deleted: bool,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        let connection = connection.sqlite();
        let applying: bool = sqlx::query_scalar("SELECT applying = 1 FROM replica_store")
            .fetch_one(&mut *connection)
            .await
            .context("reading whether a page applies")?;
        set_applying(connection, false).await?;
        touch(connection, name, deleted).await?;
        set_applying(connection, applying).await
    }

    async fn stamp_all<C: ReplicaConnection>(
        &self,
        names: &[(RecordName, bool)],
        connection: &mut C,
    ) -> anyhow::Result<()> {
        let connection = connection.sqlite();
        for (name, deleted) in names {
            touch(connection, name, *deleted).await?;
        }
        Ok(())
    }

    async fn forget_record<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM replica_record WHERE kind = ?1 AND key = ?2")
            .bind(name.kind.as_str())
            .bind(name.key.as_str())
            .execute(connection.sqlite())
            .await
            .context("forgetting a replica record's version")?;
        Ok(())
    }

    async fn receive_clock<C: ReplicaConnection>(
        &self,
        received: ReplicaHlc,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        sqlx::query("UPDATE replica_store SET clock_hlc = max(clock_hlc, ?1)")
            .bind(received.get())
            .execute(connection.sqlite())
            .await
            .context("advancing the replica clock")?;
        Ok(())
    }

    async fn sync_rev<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<ReplicaSyncRevision> {
        let sync_rev: i64 = sqlx::query_scalar("SELECT sync_rev FROM replica_store")
            .fetch_one(connection.sqlite())
            .await
            .context("reading the replica change sequence")?;
        decode_sync_rev(sync_rev)
    }

    async fn peers<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Vec<ReplicaPeer>> {
        sqlx::query(
            "SELECT peer_machine, incarnation, sync_rev, joined_at, synced_at FROM replica_peer \
             ORDER BY peer_machine",
        )
        .fetch_all(connection.sqlite())
        .await
        .context("reading the replica peers")?
        .into_iter()
        .map(|row| {
            let incarnation: Option<i64> = row.try_get("incarnation")?;
            Ok(ReplicaPeer {
                machine: MachineName::try_new(row.try_get("peer_machine")?)
                    .context("decoding a replica peer's name")?,
                cursor: incarnation
                    .map(|incarnation| {
                        anyhow::Ok(ReplicaCursor {
                            incarnation: decode_incarnation(incarnation),
                            sync_rev: decode_sync_rev(row.try_get("sync_rev")?)?,
                        })
                    })
                    .transpose()?,
                joined_at: ReplicaWallTime::from_unix_millis(row.try_get("joined_at")?),
                synced_at: row
                    .try_get::<Option<i64>, _>("synced_at")?
                    .map(ReplicaWallTime::from_unix_millis),
            })
        })
        .collect()
    }

    async fn join_peer<C: ReplicaConnection>(
        &self,
        peer: &MachineName,
        now: ReplicaWallTime,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, ?2) \
             ON CONFLICT (peer_machine) DO NOTHING",
        )
        .bind(peer.as_ref())
        .bind(now.unix_millis())
        .execute(connection.sqlite())
        .await
        .context("joining a replica peer")?;
        Ok(())
    }

    async fn leave_peer<C: ReplicaConnection>(
        &self,
        peer: &MachineName,
        connection: &mut C,
    ) -> anyhow::Result<bool> {
        let removed = sqlx::query("DELETE FROM replica_peer WHERE peer_machine = ?1")
            .bind(peer.as_ref())
            .execute(connection.sqlite())
            .await
            .context("leaving a replica peer")?
            .rows_affected();
        Ok(removed > 0)
    }

    async fn put_peer_cursor<C: ReplicaConnection>(
        &self,
        peer: &MachineName,
        cursor: ReplicaCursor,
        now: ReplicaWallTime,
        connection: &mut C,
    ) -> anyhow::Result<bool> {
        let updated = sqlx::query(
            "UPDATE replica_peer SET incarnation = ?2, sync_rev = ?3, synced_at = ?4 \
             WHERE peer_machine = ?1",
        )
        .bind(peer.as_ref())
        .bind(encode_incarnation(cursor.incarnation))
        .bind(encode_sync_rev(cursor.sync_rev)?)
        .bind(now.unix_millis())
        .execute(connection.sqlite())
        .await
        .context("storing a replica peer's cursor")?
        .rows_affected();
        Ok(updated == 1)
    }

    async fn park<C: ReplicaConnection>(
        &self,
        record: &ParkedRecord,
        now: ReplicaWallTime,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO replica_parked \
             (kind, key, version_hlc, version_machine, value, reason, parked_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (kind, key) DO UPDATE SET \
                 version_hlc = excluded.version_hlc, \
                 version_machine = excluded.version_machine, \
                 value = excluded.value, \
                 reason = excluded.reason, \
                 parked_at = excluded.parked_at",
        )
        .bind(record.name.kind.as_str())
        .bind(record.name.key.as_str())
        .bind(record.version.hlc.get())
        .bind(record.version.machine.as_ref())
        .bind(record.value.as_ref().map(EncodedRecordValue::as_bytes))
        .bind(&record.reason)
        .bind(now.unix_millis())
        .execute(connection.sqlite())
        .await
        .context("parking a replica record")?;
        Ok(())
    }

    async fn parked<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Vec<ParkedRecord>> {
        sqlx::query(
            "SELECT kind, key, version_hlc, version_machine, value, reason FROM replica_parked \
             ORDER BY parked_at, kind, key",
        )
        .fetch_all(connection.sqlite())
        .await
        .context("reading parked replica records")?
        .iter()
        .map(|row| {
            let value: Option<Vec<u8>> = row.try_get("value")?;
            Ok(ParkedRecord {
                name: decode_name(row)?,
                version: decode_version(row)?,
                value: value.map(EncodedRecordValue::new),
                reason: row.try_get("reason")?,
            })
        })
        .collect()
    }

    async fn unpark<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM replica_parked WHERE kind = ?1 AND key = ?2")
            .bind(name.kind.as_str())
            .bind(name.key.as_str())
            .execute(connection.sqlite())
            .await
            .context("unparking a replica record")?;
        Ok(())
    }
}
