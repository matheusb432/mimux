use anyhow::{Result, ensure};
use mimux_application::connections::get_lan_configuration;
use mimux_infra::{app_db::SqliteAppDb, db};
use mimux_models::{ProjectMuxSessionName, ProjectSessionIndex};
use sqlx::{Sqlite, SqlitePool, pool::PoolConnection};

pub struct Fixture {
    pub pool: SqlitePool,
    pub connection: PoolConnection<Sqlite>,
    pub db: SqliteAppDb,
    directory: tempfile::TempDir,
}

impl Fixture {
    pub async fn new(profile_count: i64, action_count: i64) -> Result<Self> {
        let artifacts = mimux_benchmarks::custom_report::workspace_root()?
            .join(".artifacts/benchmarks/sqlite-fixtures");
        std::fs::create_dir_all(&artifacts)?;
        let directory = tempfile::tempdir_in(artifacts)?;
        let pool = db::build_runtime_pool(&directory.path().join("mimux.db")).await?;
        let mut connection = pool.acquire().await?;
        let mut transaction = pool.begin().await?;
        let (initial_count, id_max): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(MAX(terminal_action_id), 0) FROM terminal_action",
        )
        .fetch_one(&mut *transaction)
        .await?;
        ensure!(
            action_count >= initial_count,
            "fixture action count {action_count} is below migrated catalog size {initial_count}"
        );
        for offset in 1..=action_count - initial_count {
            let id = id_max + offset;
            let kind = if id % 2 == 1 {
                "text"
            } else {
                "key_combination"
            };
            sqlx::query("INSERT INTO terminal_action (terminal_action_id, terminal_action_kind, display_name, icon_id) VALUES (?1, ?2, ?3, 'terminal')")
                .bind(id).bind(kind).bind(format!("Action {id:03}"))
                .execute(&mut *transaction).await?;
            if kind == "text" {
                sqlx::query("INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) VALUES (?1, 'git status', 1)")
                    .bind(id).execute(&mut *transaction).await?;
            } else {
                sqlx::query("INSERT INTO terminal_action_key_combination (terminal_action_id, key, modifier) VALUES (?1, 'x', 'control')")
                    .bind(id).execute(&mut *transaction).await?;
            }
            sqlx::query("INSERT INTO terminal_control (terminal_action_id, opacity_behavior) VALUES (?1, 'translucent_until_interaction')")
                .bind(id).execute(&mut *transaction).await?;
        }
        for index in 0_u8..29 {
            let id = format!(
                "{}{}",
                char::from(b'A' + index / 26),
                char::from(b'A' + index % 26)
            );
            let session = ProjectMuxSessionName::try_new(format!("project-{index:02}"))?;
            sqlx::query("INSERT INTO project (project_id, display_name, directory, mux_session_name, push_notifications_enabled) VALUES (?1, ?2, ?3, ?4, 1)")
                .bind(&id).bind(format!("Project {index:02}"))
                .bind(directory.path().join(&id).to_string_lossy().as_ref())
                .bind(session.as_ref()).execute(&mut *transaction).await?;
            let tab_session_names = [
                session.session_name(ProjectSessionIndex::CANONICAL),
                session.session_name(ProjectSessionIndex::new(1)),
            ];
            for name in tab_session_names.iter().take(if index < 8 { 2 } else { 0 }) {
                sqlx::query(
                    "INSERT INTO project_terminal_tab (project_id, session_name) VALUES (?1, ?2)",
                )
                .bind(&id)
                .bind(name.as_ref())
                .execute(&mut *transaction)
                .await?;
            }
        }
        sqlx::query("INSERT INTO project (project_id, display_name, directory, mux_session_name) VALUES ('ZZ', 'Resumed project', ?1, 'resumed-project')")
            .bind(directory.path().join("ZZ").to_string_lossy().as_ref())
            .execute(&mut *transaction).await?;
        for id in 1..=profile_count + 1 {
            sqlx::query("INSERT INTO profile (profile_id, name, position, appearance_color) VALUES (?1, ?2, ?3, ?4)")
                .bind(id)
                .bind(format!("Profile {id:02}"))
                .bind(id - 1)
                .bind(format!("#{id:06x}"))
                .execute(&mut *transaction)
                .await?;
            if id <= profile_count {
                sqlx::query("INSERT INTO profile_project (profile_id, project_id, position) SELECT ?1, project_id, ROW_NUMBER() OVER (ORDER BY project_id) - 1 FROM project")
                    .bind(id).execute(&mut *transaction).await?;
            }
        }
        sqlx::query("UPDATE profile_state SET active_profile_id = 1")
            .execute(&mut *transaction)
            .await?;
        sqlx::query("INSERT INTO push_subscription (endpoint, app_origin, p256dh, auth) VALUES ('https://push.example.test/subscription', 'https://mimux.example.test', zeroblob(65), zeroblob(16))")
            .execute(&mut *transaction).await?;
        transaction.commit().await?;
        get_lan_configuration::execute(&pool).await?;
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut *connection)
            .await?;
        ensure!(journal == "wal", "benchmark database must use WAL");
        Ok(Self {
            db: SqliteAppDb::new(pool.clone()),
            pool,
            connection,
            directory,
        })
    }

    pub async fn finish(self) -> Result<()> {
        let Self {
            mut connection,
            db,
            pool,
            directory,
        } = self;
        ensure!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&mut *connection)
                .await?
                .is_empty(),
            "benchmark left invalid foreign keys"
        );
        let integrity: String = sqlx::query_scalar("PRAGMA quick_check")
            .fetch_one(&mut *connection)
            .await?;
        ensure!(
            integrity == "ok",
            "benchmark database integrity failed: {integrity}"
        );
        let invalid_positions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM (SELECT profile_id FROM profile_project GROUP BY profile_id \
             HAVING MIN(position) <> 0 OR MAX(position) <> COUNT(position) - 1)",
        )
        .fetch_one(&mut *connection)
        .await?;
        ensure!(
            invalid_positions == 0,
            "benchmark left noncontiguous membership positions"
        );
        let active_unordered: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM profile_project JOIN project USING (project_id) \
             WHERE project.paused_at IS NULL AND profile_project.position IS NULL",
        )
        .fetch_one(&mut *connection)
        .await?;
        ensure!(
            active_unordered == 0,
            "benchmark left active memberships unordered"
        );
        db.shutdown().await?;
        drop(connection);
        pool.close().await;
        directory.close()?;
        Ok(())
    }
}
