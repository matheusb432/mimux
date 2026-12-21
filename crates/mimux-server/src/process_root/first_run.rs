use std::{fs, io, path::Path};

use anyhow::Context as _;
use mimux_application::{
    profiles::ensure_active_profile::{self, EnsureActiveProfile},
    projects::create_project::{self, CreateProject},
    system_settings::set_terminal_shell_lifecycle::{self, SetTerminalShellLifecycle},
    terminal_layouts::{
        get_terminal_layouts::{self, GetTerminalLayouts},
        set_default_terminal_layout::{self, SetDefaultTerminalLayout},
    },
};
use mimux_models::{
    NewProject, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, TerminalMultiplexer,
    project::text_draft::ProjectTextDraft,
};
use mimux_wire::first_run::{FILE_EXTENSION, FirstRun};

pub(super) async fn initialize(database: &Path) -> anyhow::Result<()> {
    if database.try_exists()? {
        return Ok(());
    }
    let path = database.with_added_extension(FILE_EXTENSION);
    let choices = match fs::File::open(&path) {
        Ok(file) => FirstRun::read_from(file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
    }
    .with_context(|| format!("reading {} for the first start", path.display()))?;

    // These operations commit independently. Publish the complete workspace in one step so
    // an interrupted start can retry and a concurrent start or import keeps its database.
    let directory =
        tempfile::tempdir_in(database.parent().context("locating the data directory")?)?;
    let staged = tempfile::NamedTempFile::new_in(directory.path())?.into_temp_path();
    let pool = mimux_infra::db::build_runtime_pool(&staged).await?;
    let result = seed(&pool, choices).await;
    pool.close().await;
    result.context("preparing the initial Mimux workspace")?;
    match staged.persist_noclobber(database) {
        Ok(()) => {}
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).context("installing the initial Mimux database"),
    }
    if let Err(error) = fs::remove_file(&path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "could not remove first-run choices");
    }
    Ok(())
}

async fn seed(pool: &sqlx::SqlitePool, choices: FirstRun) -> anyhow::Result<()> {
    let mut connection = pool.acquire().await?;
    set_terminal_shell_lifecycle::execute(
        SetTerminalShellLifecycle {
            terminal_shell_lifecycle: choices.lifecycle,
        },
        &mut connection,
    )
    .await?;
    if choices.lifecycle.multiplexer() == Some(TerminalMultiplexer::HerdrCore) {
        let catalog = get_terminal_layouts::execute(GetTerminalLayouts, &mut connection).await?;
        let mobile = catalog
            .layouts()
            .iter()
            .find(|layout| layout.configuration().title().as_ref() == "Mobile")
            .context("locating the initial Mobile terminal layout")?;
        set_default_terminal_layout::execute(
            SetDefaultTerminalLayout { id: mobile.id() },
            &mut connection,
        )
        .await?;
    }
    let profile_id = ensure_active_profile::execute(EnsureActiveProfile, &mut connection).await?;
    if let Some(directory) = choices.directory {
        let db = mimux_infra::app_db::SqliteAppDb::new(pool.clone());
        create_project::execute(
            CreateProject {
                profile_id: Some(profile_id),
                project: first_project(directory)?,
            },
            &db,
        )
        .await?;
        db.shutdown().await?;
    }
    // The database file moves without its write-ahead log.
    let busy: i64 = sqlx::query_scalar("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&mut *connection)
        .await?;
    anyhow::ensure!(busy == 0, "could not checkpoint the initial Mimux database");
    Ok(())
}

fn first_project(directory: ProjectPath) -> anyhow::Result<NewProject> {
    let draft = ProjectTextDraft::suggested_from_directory(&directory);
    let id = ProjectId::try_new(draft.project_id).or_else(|_| ProjectId::try_new("APP".into()))?;
    let name = ProjectName::try_new(draft.display_name)
        .or_else(|_| ProjectName::try_new("First project".into()))?;
    let session = ProjectMuxSessionName::try_new(draft.mux_session_name)
        .or_else(|_| ProjectMuxSessionName::try_new(id.as_ref().to_ascii_lowercase()))?;
    Ok(NewProject::new(id, name, directory, session))
}

#[cfg(test)]
mod tests {
    use mimux_models::TerminalShellLifecycle::{Multiplexer, Shell};

    use super::*;

    #[tokio::test]
    async fn first_start_selects_mobile_controls_for_herdr_core() {
        for (lifecycle, expected) in [
            (Multiplexer(TerminalMultiplexer::HerdrCore), "Mobile"),
            (Multiplexer(TerminalMultiplexer::Tmux), "personal"),
            (Shell, "personal"),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let database = directory.path().join("mimux.db");
            let file = fs::File::create(database.with_added_extension(FILE_EXTENSION)).unwrap();
            FirstRun {
                lifecycle,
                directory: None,
            }
            .write_to(file)
            .unwrap();
            initialize(&database).await.unwrap();
            let pool = mimux_infra::db::build_runtime_pool(&database)
                .await
                .unwrap();
            let mut connection = pool.acquire().await.unwrap();
            let catalog = get_terminal_layouts::execute(GetTerminalLayouts, &mut connection)
                .await
                .unwrap();
            let default = catalog
                .layouts()
                .iter()
                .find(|layout| layout.id() == catalog.default_layout_id())
                .unwrap();
            assert_eq!(default.configuration().title().as_ref(), expected);
            drop(connection);
            pool.close().await;
        }
    }
}
