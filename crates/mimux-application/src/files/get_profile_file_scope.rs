use std::path::Path;

use anyhow::Context as _;
use mimux_models::{ProfileFileFilter, ProfileId, ProjectId};
use sqlx::Acquire as _;
use thiserror::Error;

use crate::ports::FileSystem;

#[derive(Debug)]
pub struct GetProfileFileScope {
    pub profile_id: ProfileId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileFileRoot {
    pub project_id: ProjectId,
    pub path: std::path::PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProfileFileScope {
    AllFiles,
    ProjectDirectories { roots: Vec<ProfileFileRoot> },
}

#[derive(Debug, Error)]
pub enum GetProfileFileScopeError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    query: GetProfileFileScope,
    connection: &mut sqlx::SqliteConnection,
    file_system: &dyn FileSystem,
) -> Result<ProfileFileScope, GetProfileFileScopeError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting profile file scope read transaction")?;
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.file_filter AS "file_filter!",
            project.project_id AS "project_id?",
            project.directory AS "directory?"
        FROM profile
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
         AND profile_project.position IS NOT NULL
        LEFT JOIN project
          ON project.project_id = profile_project.project_id
         AND project.disabled_at IS NULL
        WHERE profile.profile_id = ?1
        ORDER BY profile_project.position
        "#,
        query.profile_id.as_ref(),
    )
    .fetch_all(&mut *transaction)
    .await
    .context("reading profile file scope")?;
    let Some(first) = rows.first() else {
        return Err(GetProfileFileScopeError::ProfileNotFound(query.profile_id));
    };
    let file_filter = first
        .file_filter
        .parse::<ProfileFileFilter>()
        .context("validating stored profile file filter")?;
    let project_directories = rows
        .into_iter()
        .filter_map(|row| row.project_id.zip(row.directory))
        .map(|(project_id, directory)| {
            Ok((
                ProjectId::try_new(project_id).context("validating stored project ID")?,
                directory,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    transaction
        .commit()
        .await
        .context("committing profile file scope read transaction")?;

    if file_filter == ProfileFileFilter::AllFiles {
        return Ok(ProfileFileScope::AllFiles);
    }

    let roots = project_directories
        .into_iter()
        .filter_map(|(project_id, directory)| {
            let opened = file_system.open(Path::new(&directory)).ok()?;
            opened.metadata().is_dir.then(|| ProfileFileRoot {
                project_id,
                path: opened.path().to_path_buf(),
            })
        })
        .collect();
    Ok(ProfileFileScope::ProjectDirectories { roots })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{
        get_profile_file_scope,
        test_support::{TempFileSystem, TestDatabase, project},
    };

    #[tokio::test]
    async fn returns_all_files_for_an_all_files_profile() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::AllFiles)
            .await;
        let profile_id = database.profile_id("phone").await;
        let mut connection = database.pool().acquire().await.unwrap();

        let scope = get_profile_file_scope::execute(
            GetProfileFileScope { profile_id },
            &mut connection,
            &TempFileSystem::new(home.path()),
        )
        .await
        .unwrap();

        assert_eq!(scope, ProfileFileScope::AllFiles);
    }

    #[tokio::test]
    async fn returns_ordered_enabled_project_directories() {
        let home = tempfile::tempdir().unwrap();
        let work = home.path().join("work");
        let personal = home.path().join("personal");
        let file = home.path().join("file");
        std::fs::create_dir(&work).unwrap();
        std::fs::create_dir(&personal).unwrap();
        std::fs::write(&file, "fixture").unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
        database
            .seed_projects("phone", &["PERS", "MISS", "FILE", "WORK"])
            .await;
        database
            .store_projects(&[
                project(&work, "WORK"),
                project(&file, "FILE"),
                project(home.path().join("missing"), "MISS"),
                project(&personal, "PERS"),
            ])
            .await;
        database.disable_project("FILE").await;
        let profile_id = database.profile_id("phone").await;
        let mut connection = database.pool().acquire().await.unwrap();

        let scope = get_profile_file_scope::execute(
            GetProfileFileScope { profile_id },
            &mut connection,
            &TempFileSystem::new(home.path()),
        )
        .await
        .unwrap();

        assert_eq!(
            scope,
            ProfileFileScope::ProjectDirectories {
                roots: vec![
                    ProfileFileRoot {
                        project_id: ProjectId::try_new("PERS").unwrap(),
                        path: personal.canonicalize().unwrap(),
                    },
                    ProfileFileRoot {
                        project_id: ProjectId::try_new("WORK").unwrap(),
                        path: work.canonicalize().unwrap(),
                    },
                ],
            }
        );
    }

    #[tokio::test]
    async fn rejects_an_unknown_profile_identity() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        let mut connection = database.pool().acquire().await.unwrap();
        let profile_id = ProfileId::try_new(404).unwrap();

        let error = get_profile_file_scope::execute(
            GetProfileFileScope { profile_id },
            &mut connection,
            &TempFileSystem::new(home.path()),
        )
        .await
        .unwrap_err();

        assert!(matches!(
            error,
            GetProfileFileScopeError::ProfileNotFound(id) if id == profile_id
        ));
    }
}
