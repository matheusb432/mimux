#![cfg(test)]

//! A peer's records apply through the shared stores, wait for what they reference, and lose to
//! the references this box still holds.

use mimux_application::{
    ports::app_db::AppDb as _,
    projects::project_store::ProjectReadStore as _,
    workspace::{
        kinds::{CoreRecordKinds, core_envelopes},
        workspace_store::WorkspaceApplied,
    },
};
use mimux_infra::{app_db::SqliteAppDb, workspace::store::SqliteWorkspaceStore};
use mimux_models::{
    MachineName, ProjectId, SessionName,
    connections::PairedDeviceId,
    workspace::{
        PairedDevicePasscodeSecretsValue, PairedDevicePasscodeValue, PairedDeviceValue,
        ProfileProjectsValue, ProfileValue, ProjectTabValue, ProjectTabsValue, ProjectValue,
        SharedId, TerminalKeybarValue, TerminalLayoutValue, WorkspaceRecord, WorkspaceRecordId,
        WorkspaceRecordKind, WorkspaceRecordValue,
    },
};
use mimux_replica_application::{
    add_union_records::{self, AddUnionRecords},
    adopt_replica_records::{self, AdoptReplicaRecords},
    apply_replica_records::{self, ApplyReplicaRecords},
    get_replica_store::{self, GetReplicaStore},
    list_replica_records::{self, ListReplicaRecords},
    open_replica_store::{self, OpenReplicaStore},
    retry_parked_replica_records::{self, RetryParkedReplicaRecords},
};
use mimux_replica_models::{
    EncodedRecordValue, RecordEnvelope, RecordName, RecordPage, ReplicaApplyRefusal, ReplicaHlc,
    ReplicaStoreIncarnation, ReplicaSyncRevision, ReplicaVersion, ReplicaWallTime,
};

const NOW: ReplicaWallTime = ReplicaWallTime::from_unix_millis(1_800_000_000_000);

const fn after_now(offset_millis: i64) -> ReplicaWallTime {
    ReplicaWallTime::from_unix_millis(NOW.unix_millis() + offset_millis)
}

struct Database {
    db: SqliteAppDb,
    pool: sqlx::SqlitePool,
    _directory: tempfile::TempDir,
}

async fn database() -> Database {
    database_named(
        "tower",
        &["INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#102030')"],
    )
    .await
}

/// A box named `machine` whose store opened after `statements` ran.
async fn database_named(machine: &str, statements: &[&'static str]) -> Database {
    let directory = tempfile::tempdir().unwrap();
    let pool =
        mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(directory.path()))
            .await
            .unwrap();
    sqlx::query("INSERT INTO local_machine (local_machine_id, name) VALUES (1, ?1)")
        .bind(machine)
        .execute(&pool)
        .await
        .unwrap();
    for statement in statements {
        sqlx::raw_sql(*statement).execute(&pool).await.unwrap();
    }
    let db = SqliteAppDb::new(pool.clone());
    open_replica_store::execute(
        OpenReplicaStore {
            fresh_incarnation: ReplicaStoreIncarnation::new(1),
        },
        &db,
        &kinds(&db),
    )
    .await
    .unwrap();
    Database {
        db,
        pool,
        _directory: directory,
    }
}

fn kinds(db: &SqliteAppDb) -> CoreRecordKinds<SqliteWorkspaceStore> {
    CoreRecordKinds::new(db.workspace()).unwrap()
}

/// Core's record that `name` names.
fn core_id(name: &RecordName) -> WorkspaceRecordId {
    WorkspaceRecordId::try_from_record_name(name).unwrap()
}

/// What a page or a retry changed, by core's identities.
#[derive(Debug, Default)]
struct Applied {
    applied: Vec<(WorkspaceRecordKind, WorkspaceApplied)>,
    parked: Vec<(WorkspaceRecordId, ReplicaApplyRefusal)>,
    kept: Vec<WorkspaceRecordId>,
}

impl Applied {
    fn new(
        applied: Vec<(RecordName, (WorkspaceRecordKind, WorkspaceApplied))>,
        parked: Vec<(RecordName, ReplicaApplyRefusal)>,
        kept: &[RecordName],
    ) -> Self {
        Self {
            applied: applied.into_iter().map(|(_, applied)| applied).collect(),
            parked: parked
                .into_iter()
                .filter(|(name, _)| name.kind.module() == "core")
                .map(|(name, refusal)| (core_id(&name), refusal))
                .collect(),
            kept: kept.iter().map(core_id).collect(),
        }
    }
}

async fn apply_envelopes(
    database: &Database,
    records: Vec<RecordEnvelope>,
    through: ReplicaSyncRevision,
    caught_up: bool,
) -> Applied {
    let applied = apply_replica_records::execute(
        ApplyReplicaRecords {
            peer: MachineName::try_new("gus".to_owned()).unwrap(),
            incarnation: ReplicaStoreIncarnation::new(9),
            page: RecordPage::try_new(records, through).unwrap(),
            caught_up,
            now: NOW,
        },
        &database.db,
        &kinds(&database.db),
    )
    .await
    .unwrap();
    Applied::new(applied.applied, applied.parked, &applied.kept)
}

/// A version from the peer later than anything this box stamped.
fn version(offset: i64) -> ReplicaVersion {
    ReplicaVersion {
        hlc: ReplicaHlc::default().tick(after_now(offset)),
        machine: MachineName::try_new("gus".to_owned()).unwrap(),
    }
}

fn record(
    sync_rev: u64,
    id: WorkspaceRecordId,
    version: ReplicaVersion,
    value: Option<WorkspaceRecordValue>,
) -> WorkspaceRecord {
    WorkspaceRecord::try_new(id, version, ReplicaSyncRevision::new(sync_rev), value).unwrap()
}

async fn apply(database: &Database, records: Vec<WorkspaceRecord>) -> Applied {
    apply_page(database, records, true).await
}

async fn apply_page(
    database: &Database,
    records: Vec<WorkspaceRecord>,
    caught_up: bool,
) -> Applied {
    let through = records
        .iter()
        .map(WorkspaceRecord::sync_rev)
        .max()
        .unwrap_or_default();
    apply_envelopes(
        database,
        core_envelopes(&records).unwrap(),
        through,
        caught_up,
    )
    .await
}

async fn shared_id(database: &Database, statement: &'static str) -> SharedId {
    SharedId::try_new(
        sqlx::query_scalar(statement)
            .fetch_one(&database.pool)
            .await
            .unwrap(),
    )
    .unwrap()
}

fn project_value(name: &str, paused: bool) -> ProjectValue {
    ProjectValue {
        display_name: name.to_owned(),
        directory: format!("/projects/{name}"),
        mux_session_name: name.to_lowercase(),
        color: None,
        appearance_icon: "folder-git-2".to_owned(),
        appearance_color_override: None,
        created_at: "2026-11-13T00:00:00.000Z".to_owned(),
        paused_at: paused.then(|| "2026-11-13T01:00:00.000Z".to_owned()),
        viewable_extensions: "[\"md\"]".to_owned(),
        file_ignore_mode: "gitignore".to_owned(),
        upload_directory_kind: "relative".to_owned(),
        upload_directory: ".mimux/uploaded".to_owned(),
        push_notifications_enabled: None,
        terminal_tab_title: "icon_session_name".to_owned(),
        quick_read_mode: "all".to_owned(),
        terminal_layout: None,
        git_remote: None,
        affiliation: "personal".to_owned(),
        groups: Vec::new(),
        include_in_full_export: true,
        build_delivery: "on".to_owned(),
        paused_by: paused.then(|| "id".to_owned()),
        unmanaged_at: None,
    }
}

fn project_id(id: &str) -> ProjectId {
    ProjectId::try_new(id.to_owned()).unwrap()
}

fn project_record(sync_rev: u64, id: &str, offset: i64, paused: bool) -> WorkspaceRecord {
    record(
        sync_rev,
        WorkspaceRecordId::Project(project_id(id)),
        version(offset),
        Some(WorkspaceRecordValue::Project(Box::new(project_value(
            &id.to_lowercase(),
            paused,
        )))),
    )
}

async fn memberships(database: &Database) -> Vec<(String, Option<i64>)> {
    sqlx::query_as(
        "SELECT project_id, position FROM profile_project ORDER BY position IS NULL, position, \
         project_id",
    )
    .fetch_all(&database.pool)
    .await
    .unwrap()
}

mod adoption;
mod passcodes;
mod profiles;
mod references;
mod retries;
mod tool_layouts;
