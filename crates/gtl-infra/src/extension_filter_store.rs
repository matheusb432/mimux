use gtl_application::{
    diffs::{
        get_repository_extension_filter,
        save_repository_extension_filter::{self, SaveRepositoryExtensionFilter},
    },
    ports::{ExtensionFilterReader, ExtensionFilterWriter},
};
use gtl_models::{diffs::ExtensionFilter, paths::RepositoryRoot};

use crate::app_state::SqliteAppState;

impl ExtensionFilterReader for SqliteAppState {
    fn extension_filter(&self, repository: &RepositoryRoot) -> anyhow::Result<ExtensionFilter> {
        self.block_on(async {
            get_repository_extension_filter::execute(repository, &mut *self.connection().await?)
                .await
        })
    }
}

impl ExtensionFilterWriter for SqliteAppState {
    fn save_extension_filter(
        &self,
        repository: &RepositoryRoot,
        filter: &ExtensionFilter,
    ) -> anyhow::Result<()> {
        self.block_on(async {
            save_repository_extension_filter::execute(
                &SaveRepositoryExtensionFilter { repository, filter },
                &mut *self.connection().await?,
            )
            .await
        })
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::diffs::{ExtensionFilterMode, FileExtensions};

    use super::*;

    fn repository(directory: &tempfile::TempDir) -> RepositoryRoot {
        RepositoryRoot::try_new(directory.path().join("repo")).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn saved_filters_round_trip_per_repository_and_inactive_filters_are_forgotten() {
        let directory = tempfile::tempdir().unwrap();
        let database = SqliteAppState::open_for_test(directory.path())
            .await
            .unwrap();
        let repository = repository(&directory);
        let other = RepositoryRoot::try_new(directory.path().join("other")).unwrap();
        let only_rust = ExtensionFilter::new(
            ExtensionFilterMode::Only,
            FileExtensions::new(["rs", "toml"]),
        );

        assert_eq!(
            database.extension_filter(&repository).unwrap(),
            ExtensionFilter::default()
        );
        database
            .save_extension_filter(&repository, &only_rust)
            .unwrap();
        assert_eq!(database.extension_filter(&repository).unwrap(), only_rust);
        assert_eq!(
            database.extension_filter(&other).unwrap(),
            ExtensionFilter::default()
        );

        let hide_locks =
            ExtensionFilter::new(ExtensionFilterMode::Hide, FileExtensions::new(["lock"]));
        database
            .save_extension_filter(&repository, &hide_locks)
            .unwrap();
        assert_eq!(database.extension_filter(&repository).unwrap(), hide_locks);

        database
            .save_extension_filter(
                &repository,
                &ExtensionFilter::new(ExtensionFilterMode::Only, FileExtensions::default()),
            )
            .unwrap();
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM git_repository_extension_filters")
            .fetch_one(&mut *database.connection().await.unwrap())
            .await
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn corrupt_saved_filters_are_errors() {
        let directory = tempfile::tempdir().unwrap();
        let database = SqliteAppState::open_for_test(directory.path())
            .await
            .unwrap();
        let repository = repository(&directory);
        sqlx::query(
            "INSERT INTO git_repository_extension_filters (repository_root, mode, extensions_json) VALUES (?1, 'hide', '[1]')",
        )
        .bind(repository.to_str().unwrap())
        .execute(&mut *database.connection().await.unwrap())
        .await
        .unwrap();

        assert!(database.extension_filter(&repository).is_err());
    }
}
