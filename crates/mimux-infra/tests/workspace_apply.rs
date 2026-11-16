#![cfg(test)]

//! A peer's records apply through the shared stores, wait for what they reference, and lose to
//! the references this box still holds.

use mimux_application::{
    ports::app_db::AppDb as _,
    projects::project_store::ProjectReadStore as _,
    workspace::{
        add_workspace_devices::{self, AddWorkspaceDevices},
        adopt_workspace::{self, AdoptWorkspace, AdoptedWorkspace},
        apply_workspace_records::{self, AppliedWorkspaceRecords, ApplyWorkspaceRecords},
        get_workspace_store::{self, GetWorkspaceStore},
        list_workspace_records::{self, ListWorkspaceRecords},
        open_workspace_store::{self, OpenWorkspaceStore},
        retry_parked_workspace_records::{self, RetryParkedWorkspaceRecords},
        workspace_store::WorkspaceApplyRefusal,
    },
};
use mimux_infra::app_db::SqliteAppDb;
use mimux_models::{
    MachineName, ProjectId, SessionName,
    connections::PairedDeviceId,
    workspace::{
        EncodedWorkspaceRecord, PairedDeviceValue, ProfileProjectsValue, ProfileValue,
        ProjectTabValue, ProjectTabsValue, ProjectValue, SharedId, TerminalKeybarValue,
        TerminalLayoutValue, UnreadWorkspaceRecord, WorkspaceHlc, WorkspaceRecord,
        WorkspaceRecordId, WorkspaceRecordPage, WorkspaceRecordValue, WorkspaceStoreIncarnation,
        WorkspaceSyncRevision, WorkspaceVersion,
    },
};

const NOW: i64 = 1_800_000_000_000;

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
    let mut connection = pool.acquire().await.unwrap();
    open_workspace_store::execute(
        OpenWorkspaceStore {
            fresh_incarnation: WorkspaceStoreIncarnation::new(1),
        },
        &mut connection,
    )
    .await
    .unwrap();
    drop(connection);
    Database {
        db: SqliteAppDb::new(pool.clone()),
        pool,
        _directory: directory,
    }
}

/// A version from the peer later than anything this box stamped.
fn version(offset: i64) -> WorkspaceVersion {
    WorkspaceVersion {
        hlc: WorkspaceHlc::default().tick(NOW + offset),
        machine: MachineName::try_new("gus".to_owned()).unwrap(),
    }
}

fn record(
    sync_rev: u64,
    id: WorkspaceRecordId,
    version: WorkspaceVersion,
    value: Option<WorkspaceRecordValue>,
) -> WorkspaceRecord {
    WorkspaceRecord::try_new(id, version, WorkspaceSyncRevision::new(sync_rev), value).unwrap()
}

async fn apply(database: &Database, records: Vec<WorkspaceRecord>) -> AppliedWorkspaceRecords {
    apply_page(database, records, true).await
}

async fn apply_page(
    database: &Database,
    records: Vec<WorkspaceRecord>,
    caught_up: bool,
) -> AppliedWorkspaceRecords {
    let through = records
        .iter()
        .map(WorkspaceRecord::sync_rev)
        .max()
        .unwrap_or_default();
    apply_workspace_records::execute(
        ApplyWorkspaceRecords {
            peer: MachineName::try_new("gus".to_owned()).unwrap(),
            incarnation: WorkspaceStoreIncarnation::new(9),
            page: WorkspaceRecordPage::try_new(records, through).unwrap(),
            unread: Vec::new(),
            caught_up,
            now_unix_millis: NOW,
        },
        &database.db,
    )
    .await
    .unwrap()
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
mod profiles;
mod references;
mod retries;
