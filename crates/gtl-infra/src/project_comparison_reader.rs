use gtl_application::{ports::ProjectComparisonReader, projects::get_project_comparison_branch};
use gtl_models::{paths::RepositoryRoot, projects::comparison::ComparisonBranch};
use sqlx::SqliteConnection;

use crate::app_state::SqliteAppState;

impl ProjectComparisonReader for SqliteAppState {
    fn comparison_branch(&self, path: &RepositoryRoot) -> anyhow::Result<Option<ComparisonBranch>> {
        let Some(source) = path.as_ref().to_str() else {
            return Ok(None);
        };
        let Ok(source) = gtl_models::projects::catalogue::ProjectDirectorySource::try_new(source)
        else {
            return Ok(None);
        };
        self.block_on(async {
            let mut connection = self.connection().await?;
            match get_project_comparison_branch::execute(&source, &mut connection).await {
                Ok(branch) => Ok(branch),
                Err(_) if !catalogue_tables_available(&mut connection).await? => Ok(None),
                Err(error) => Err(error),
            }
        })
    }
}

async fn catalogue_tables_available(connection: &mut SqliteConnection) -> sqlx::Result<bool> {
    let count = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!: i64" FROM sqlite_schema
           WHERE type = 'table' AND name IN ('git_projects', 'git_project_sources')"#
    )
    .fetch_one(connection)
    .await?;
    Ok(count == 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn absolute_repository_uses_default_when_catalogue_tables_are_unavailable() {
        let directory = tempfile::tempdir().unwrap();
        let database = SqliteAppState::open_for_test(directory.path())
            .await
            .unwrap();
        let repository =
            RepositoryRoot::try_new(directory.path().join("outside-home-repo")).unwrap();
        {
            let mut connection = database.connection().await.unwrap();
            sqlx::query(
                "INSERT INTO git_project_sources (source_kind, source_value) VALUES ('directory', ?1)",
            )
            .bind(repository.to_string())
            .execute(&mut *connection)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO git_projects (id, source_id, title, comparison_branch) VALUES ('OHR', last_insert_rowid(), 'Outside home', 'develop')",
            )
            .execute(&mut *connection)
            .await
            .unwrap();
        }
        let saved = database.comparison_branch(&repository).unwrap();
        assert_eq!(saved.unwrap().to_string(), "develop");

        sqlx::raw_sql("ALTER TABLE git_projects RENAME TO unavailable_projects")
            .execute(&mut *database.connection().await.unwrap())
            .await
            .unwrap();
        assert!(database.comparison_branch(&repository).unwrap().is_none());
    }
}
