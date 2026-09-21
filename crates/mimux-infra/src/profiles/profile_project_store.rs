use anyhow::Context as _;
use mimux_application::profiles::profile_project_store::{ProfileProjectStore, ProjectMembership};
use mimux_models::{ProfileId, ProjectId};

use crate::app_db::SqliteAppDbTransaction;

pub struct SqliteProfileStore;
impl ProfileProjectStore<SqliteAppDbTransaction> for SqliteProfileStore {
    async fn project_count(
        &self,
        profile: ProfileId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Option<i64>> {
        sqlx::query_scalar!("SELECT (SELECT COUNT(*) FROM profile_project WHERE profile_id = ?1) AS `count!: i64` FROM profile WHERE profile_id = ?1", profile.as_ref())
            .fetch_optional(tx.connection()).await.context("counting profile project memberships")
    }

    async fn append_project(
        &self,
        profile: ProfileId,
        project: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query!("INSERT INTO profile_project (profile_id, project_id, position) SELECT ?1, ?2, COALESCE(MAX(position), -1) + 1 FROM profile_project WHERE profile_id = ?1", profile.as_ref(), project.as_ref())
            .execute(tx.connection()).await.context("appending created project to profile")?;
        Ok(())
    }

    async fn project_memberships(
        &self,
        id: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Vec<ProjectMembership>> {
        let rows = sqlx::query!("SELECT profile_id, position FROM profile_project WHERE project_id = ?1 ORDER BY profile_id", id.as_ref()).fetch_all(tx.connection()).await.context("reading project memberships")?;
        rows.into_iter()
            .map(|row| {
                Ok(ProjectMembership {
                    profile_id: ProfileId::try_new(row.profile_id)
                        .context("decoding profile identity")?,
                    position: row.position,
                })
            })
            .collect()
    }
    async fn clear_project_positions(
        &self,
        id: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query!(
            "UPDATE profile_project SET position = NULL WHERE project_id = ?1",
            id.as_ref()
        )
        .execute(tx.connection())
        .await
        .context("clearing project positions")?;
        Ok(())
    }
    async fn compact_project_positions_after(
        &self,
        profile: ProfileId,
        removed_position: i64,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let connection = tx.connection();
        let profile_id = *profile.as_ref();
        let row_count = sqlx::query_scalar!(
            "SELECT COUNT(position) FROM profile_project WHERE profile_id = ?1",
            profile_id,
        )
        .fetch_one(&mut *connection)
        .await
        .context("counting ordered profile projects")?;
        let offset = row_count + 1;
        sqlx::query!(
            "UPDATE profile_project \
         SET position = position + ?1 \
         WHERE profile_id = ?2 AND position > ?3",
            offset,
            profile_id,
            removed_position,
        )
        .execute(&mut *connection)
        .await
        .context("moving later profile projects to temporary positions")?;
        sqlx::query!(
            "UPDATE profile_project \
         SET position = position - ?1 - 1 \
         WHERE profile_id = ?2 AND position >= ?3 + ?1 + 1",
            offset,
            profile_id,
            removed_position,
        )
        .execute(&mut *connection)
        .await
        .context("compacting later profile project positions")?;

        Ok(())
    }

    async fn append_project_positions(
        &self,
        id: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let connection = tx.connection();
        let profile_ids = sqlx::query_scalar!(
            "SELECT profile_id FROM profile_project WHERE project_id = ?1 ORDER BY profile_id",
            id.as_ref(),
        )
        .fetch_all(&mut *connection)
        .await
        .context("reading retained project memberships")?;
        for profile_id in profile_ids {
            sqlx::query!(
                r#"
            UPDATE profile_project
            SET position = (
                SELECT COALESCE(MAX(position), -1) + 1
                FROM profile_project AS ordered_project
                WHERE ordered_project.profile_id = ?1
            )
            WHERE profile_id = ?1
              AND project_id = ?2
              AND position IS NULL
            "#,
                profile_id,
                id.as_ref(),
            )
            .execute(&mut *connection)
            .await
            .context("appending enabled project membership")?;
        }

        Ok(())
    }
}
