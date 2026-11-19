use gtl_application::{ports::ProjectComparisonReader, projects::get_project_comparison_branch};
use gtl_models::{paths::RepositoryRoot, projects::comparison::ComparisonBranch};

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
            get_project_comparison_branch::execute(
                &source,
                self.project_catalogue().as_ref(),
                &mut connection,
            )
            .await
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gtl_application::{
        ports::InMemoryProjectCatalogue,
        utils::{add_git_project, catalogue_project},
    };

    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_git_projects_directory_reads_its_comparison_branch_and_others_read_none() {
        let directory = tempfile::tempdir().unwrap();
        let catalogue = Arc::new(InMemoryProjectCatalogue::default());
        let database =
            SqliteAppState::open_for_test_with_catalogue(directory.path(), catalogue.clone())
                .await
                .unwrap();
        let repository =
            RepositoryRoot::try_new(directory.path().join("outside-home-repo")).unwrap();
        {
            let mut connection = database.connection().await.unwrap();
            add_git_project(
                &catalogue,
                &mut connection,
                catalogue_project("OHR", "Outside home", &repository.to_string()),
            )
            .await;
            sqlx::query("UPDATE git_project_settings SET comparison_branch = 'develop'")
                .execute(&mut *connection)
                .await
                .unwrap();
        }
        let saved = database.comparison_branch(&repository).unwrap();
        assert_eq!(saved.unwrap().to_string(), "develop");

        let other = RepositoryRoot::try_new(directory.path().join("other-repo")).unwrap();
        assert!(database.comparison_branch(&other).unwrap().is_none());
    }
}
