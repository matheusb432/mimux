use anyhow::Context as _;
use mimux_models::{ProfileFileFilter, ProfileId, ProjectId};
use sqlx::Acquire as _;
use thiserror::Error;

use super::profile_file_scope;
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
    let scope = profile_file_scope::load(query.profile_id, &mut transaction)
        .await?
        .ok_or(GetProfileFileScopeError::ProfileNotFound(query.profile_id))?;
    transaction
        .commit()
        .await
        .context("committing profile file scope read transaction")?;

    if scope.file_filter == ProfileFileFilter::AllFiles {
        return Ok(ProfileFileScope::AllFiles);
    }

    let roots = scope
        .projects
        .into_iter()
        .filter_map(|project| {
            let opened = file_system.open(project.configured_root.as_path()).ok()?;
            opened.metadata().is_dir.then(|| ProfileFileRoot {
                project_id: project.project_id,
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
    async fn returns_ordered_active_project_directories() {
        let home = tempfile::tempdir().unwrap();
        let clients = home.path().join("clients");
        let personal = home.path().join("personal");
        let file = home.path().join("file");
        std::fs::create_dir(&clients).unwrap();
        std::fs::create_dir(&personal).unwrap();
        std::fs::write(&file, "fixture").unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
        database
            .seed_projects("phone", &["PERS", "MISS", "FILE", "CLNT"])
            .await;
        database
            .store_projects(&[
                project(&clients, "CLNT"),
                project(&file, "FILE"),
                project(home.path().join("missing"), "MISS"),
                project(&personal, "PERS"),
            ])
            .await;
        database.pause_project("FILE").await;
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
                        project_id: ProjectId::try_new("PERS".to_owned()).unwrap(),
                        path: personal.canonicalize().unwrap(),
                    },
                    ProfileFileRoot {
                        project_id: ProjectId::try_new("CLNT".to_owned()).unwrap(),
                        path: clients.canonicalize().unwrap(),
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
