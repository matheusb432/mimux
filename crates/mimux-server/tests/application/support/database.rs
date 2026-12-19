use mimux_models::{ProfileId, ProjectId};
use sqlx::{Sqlite, SqlitePool, pool::PoolConnection};

use super::{ProfileFixture, ProjectFixture};

pub(crate) struct TestDatabase {
    pool: SqlitePool,
    _directory: tempfile::TempDir,
}

impl TestDatabase {
    pub(crate) async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let database_path = mimux_infra::db::database_path_in(directory.path());
        crate::support::database::prepare(&database_path);
        let pool = mimux_infra::db::build_runtime_pool(&database_path)
            .await
            .unwrap();
        Self {
            pool,
            _directory: directory,
        }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub(crate) async fn connection(&self) -> PoolConnection<Sqlite> {
        self.pool.acquire().await.unwrap()
    }

    pub(crate) async fn insert_profile(&self, fixture: ProfileFixture) -> ProfileId {
        let profile_id = sqlx::query_scalar(
            "INSERT INTO profile (\
                name, position, file_filter, appearance_icon, appearance_color\
             ) \
             SELECT ?1, COALESCE(MAX(position), -1) + 1, ?2, ?3, ?4 FROM profile \
             RETURNING profile_id",
        )
        .bind(fixture.name.as_str())
        .bind(fixture.file_filter.as_str())
        .bind(fixture.appearance.icon().as_str())
        .bind(fixture.appearance.color().rgb().to_string())
        .fetch_one(&self.pool)
        .await
        .unwrap();
        ProfileId::try_new(profile_id).unwrap()
    }

    pub(crate) async fn insert_project(&self, fixture: ProjectFixture) {
        let normalized = fixture.project_id.as_ref().to_ascii_lowercase();
        let paused_at = fixture.paused.then_some("2026-09-18T00:00:00.000Z");
        let paused_by = fixture.paused.then_some("id");
        sqlx::query(
            "INSERT INTO project (\
                project_id, display_name, directory, mux_session_name, paused_at, paused_by\
             ) VALUES (?1, ?2, ?3, ?2, ?4, ?5)",
        )
        .bind(fixture.project_id.as_ref())
        .bind(&normalized)
        .bind(format!("/projects/{normalized}"))
        .bind(paused_at)
        .bind(paused_by)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    pub(crate) async fn insert_profile_project(
        &self,
        profile_id: ProfileId,
        project_id: &ProjectId,
        position: Option<i64>,
    ) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO profile_project (profile_id, project_id, position) \
             VALUES (?1, ?2, ?3) \
             RETURNING profile_project_id",
        )
        .bind(profile_id.as_ref())
        .bind(project_id.as_ref())
        .bind(position)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    pub(crate) async fn insert_profile_projects(
        &self,
        profile_id: ProfileId,
        project_ids: &[ProjectId],
    ) {
        for (position, project_id) in project_ids.iter().enumerate() {
            self.insert_profile_project(
                profile_id,
                project_id,
                Some(i64::try_from(position).unwrap()),
            )
            .await;
        }
    }
}
