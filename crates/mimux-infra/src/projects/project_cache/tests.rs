use mimux_application::{
    ports::app_db::{AppDb, AppDbTransaction},
    projects::project_store::{ProjectReadStore, ProjectWriteStore},
};
use mimux_models::{ProjectId, ProjectStatus};
use tokio::sync::oneshot;

use super::*;
use crate::app_db::SqliteAppDb;

async fn database() -> (SqliteAppDb, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let pool = crate::db::build_runtime_pool(&crate::db::database_path_in(directory.path()))
        .await
        .unwrap();
    sqlx::query("INSERT INTO project (project_id, display_name, directory, mux_session_name) VALUES ('MUX', 'Mimux', '/projects/mimux', 'mimux')").execute(&pool).await.unwrap();
    (SqliteAppDb::new(pool), directory)
}

fn project_id() -> ProjectId {
    ProjectId::try_new("MUX").unwrap()
}

async fn await_cached(db: &SqliteAppDb) -> Arc<[Project]> {
    tokio::time::timeout(PROJECT_CACHE_WAIT_MAX, async {
        loop {
            if let Some(projects) = db.state.project_cache.cached().await {
                return projects;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn writes_complete_while_refetch_is_blocked_and_background_work_warms_the_cache() {
    let (db, _directory) = database().await;
    assert!(
        db.projects()
            .get(&project_id(), &db)
            .await
            .unwrap()
            .unwrap()
            .is_active()
    );
    let loading = db.state.project_cache.loading.lock().await;
    for status in [
        ProjectStatus::Paused,
        ProjectStatus::Active,
        ProjectStatus::Paused,
    ] {
        let mut tx = db.begin_write().await.unwrap();
        db.projects()
            .set_status(&project_id(), status, &mut tx)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), tx.commit())
            .await
            .unwrap()
            .unwrap();
    }
    assert!(db.state.project_cache.cached().await.is_none());
    drop(loading);
    assert!(!await_cached(&db).await[0].is_active());

    // A warm read succeeds even when every database connection is held elsewhere.
    let mut connections = Vec::new();
    for _ in 0..db.state.pool.options().get_max_connections() {
        connections.push(db.state.pool.acquire().await.unwrap());
    }
    assert!(
        !tokio::time::timeout(Duration::from_millis(100), db.projects().list(&db))
            .await
            .unwrap()
            .unwrap()[0]
            .is_active()
    );
    assert!(
        !tokio::time::timeout(
            Duration::from_millis(100),
            db.projects().get(&project_id(), &db)
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .is_active()
    );
    assert!(
        tokio::time::timeout(
            Duration::from_millis(100),
            db.projects().get(&ProjectId::try_new("ZZZ").unwrap(), &db)
        )
        .await
        .unwrap()
        .unwrap()
        .is_none()
    );
    drop(connections);
    db.shutdown().await.unwrap();
}

#[tokio::test]
async fn cancelled_commit_caller_cannot_release_readers_before_sqlite_finishes() {
    let (db, _directory) = database().await;
    db.projects().list(&db).await.unwrap();
    let mut tx = db.begin_write().await.unwrap();
    db.projects()
        .set_status(&project_id(), ProjectStatus::Paused, &mut tx)
        .await
        .unwrap();
    let (entered, waiting) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let mut entered = Some(entered);
    tx.connection()
        .lock_handle()
        .await
        .unwrap()
        .set_commit_hook(move || {
            if let Some(entered) = entered.take() {
                let _ = entered.send(());
                return blocked.recv_timeout(Duration::from_secs(3)).is_ok();
            }
            true
        });
    let caller = tokio::spawn(tx.commit());
    tokio::time::timeout(Duration::from_secs(1), waiting)
        .await
        .unwrap()
        .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    let projects = db.projects();
    let read = projects.list(&db);
    tokio::pin!(read);
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut read)
            .await
            .is_err()
    );
    release.send(()).unwrap();
    assert!(
        !tokio::time::timeout(PROJECT_CACHE_WAIT_MAX, read)
            .await
            .unwrap()
            .unwrap()[0]
            .is_active()
    );
    db.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejected_commit_does_not_publish_the_mutation() {
    let (db, _directory) = database().await;
    db.projects().list(&db).await.unwrap();
    let mut tx = db.begin_write().await.unwrap();
    db.projects()
        .set_status(&project_id(), ProjectStatus::Paused, &mut tx)
        .await
        .unwrap();
    tx.connection()
        .lock_handle()
        .await
        .unwrap()
        .set_commit_hook(|| false);
    assert!(tx.commit().await.is_err());
    assert!(db.projects().list(&db).await.unwrap()[0].is_active());
    db.shutdown().await.unwrap();
}

#[tokio::test]
async fn project_status_reads_see_their_write_transaction() {
    let (db, _directory) = database().await;
    let mut write = db.begin_write().await.unwrap();
    assert_eq!(
        db.projects()
            .status(&project_id(), &mut write)
            .await
            .unwrap(),
        Some(ProjectStatus::Active)
    );
    db.projects()
        .set_status(&project_id(), ProjectStatus::Paused, &mut write)
        .await
        .unwrap();
    assert_eq!(
        db.projects()
            .status(&project_id(), &mut write)
            .await
            .unwrap(),
        Some(ProjectStatus::Paused)
    );
    write.commit().await.unwrap();
    assert!(!db.projects().list(&db).await.unwrap()[0].is_active());
    db.shutdown().await.unwrap();
}

#[tokio::test]
async fn layout_deletion_refreshes_projects_changed_by_foreign_keys() {
    use mimux_application::terminal_layouts::delete_terminal_layout::{self, DeleteTerminalLayout};
    use mimux_models::terminal_layout::TerminalLayoutId;
    let (db, _directory) = database().await;
    let pool = &db.state.pool;
    // Seed before the first cache load; the runtime mutation goes through the interactor.
    let layout_id = sqlx::query_scalar::<_, i64>("INSERT INTO terminal_layout (title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id) SELECT 'Other', icon_id, color, cmd_palette_menu_id, terminal_keybar_id FROM terminal_layout LIMIT 1 RETURNING terminal_layout_id").fetch_one(pool).await.unwrap();
    sqlx::query("UPDATE project SET terminal_layout_id = ? WHERE project_id = 'MUX'")
        .bind(layout_id)
        .execute(pool)
        .await
        .unwrap();
    assert!(
        db.projects().list(&db).await.unwrap()[0]
            .terminal_layout()
            .selection()
            .is_some()
    );
    delete_terminal_layout::execute(
        DeleteTerminalLayout {
            id: TerminalLayoutId::try_new(layout_id).unwrap(),
        },
        &db,
    )
    .await
    .unwrap();
    assert!(
        db.projects().list(&db).await.unwrap()[0]
            .terminal_layout()
            .selection()
            .is_none()
    );
    db.shutdown().await.unwrap();
}

#[tokio::test]
async fn unrelated_writes_preserve_the_project_snapshot() {
    use mimux_application::profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore;
    let (db, _directory) = database().await;
    let before = db.projects().list(&db).await.unwrap();
    let mut tx = db.begin_write().await.unwrap();
    db.terminal_tabs()
        .close_for_project(&project_id(), &mut tx)
        .await
        .unwrap();
    let during = tokio::time::timeout(Duration::from_millis(100), db.projects().list(&db))
        .await
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&before, &during));
    tx.commit().await.unwrap();
    assert!(Arc::ptr_eq(
        &before,
        &db.projects().list(&db).await.unwrap()
    ));
    db.shutdown().await.unwrap();
}

#[tokio::test]
async fn idle_worker_does_not_keep_the_database_owner_alive() {
    let (db, _directory) = database().await;
    let state = Arc::downgrade(&db.state);
    drop(db);
    assert!(state.upgrade().is_none());
}
