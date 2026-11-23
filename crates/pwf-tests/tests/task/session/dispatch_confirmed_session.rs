use std::{
    convert::Infallible,
    path::{Path, PathBuf},
    sync::Arc,
};

use pwf_application::{
    ports::{
        confirmation::{ConfirmationClient, ConfirmationClientError},
        project_worktree::ProjectWorktreeClient,
        task_vault::TaskMutationError,
    },
    task::session::{
        dispatch_confirmed_session, dispatch_confirmed_session::DispatchConfirmedSessionError,
        prepare_session::SessionPlanningClients,
    },
};
use pwf_infra::user_settings::TomlSettingsStore;
use pwf_models::{
    project::{HomeDirectory, Project},
    session::{Agent, SessionEffort, SessionTaskIds},
    task::TaskId,
};
use pwf_wire::task::{
    TaskRecord,
    session::{DispatchedSession, PlanSession, SessionDispatchPreflight},
};

use crate::support::{
    ExistingProjectDirectory, InMemoryStore, insert_project, project, task_record,
};

struct EditThenAccept {
    store: InMemoryStore,
    project: Project,
    id: TaskId,
}

impl ConfirmationClient for EditThenAccept {
    type Confirmation = SessionDispatchPreflight;

    fn confirm(
        &mut self,
        _confirmation: SessionDispatchPreflight,
    ) -> futures::future::BoxFuture<'_, Result<bool, ConfirmationClientError>> {
        self.store.externally_edit_task(&self.project, &self.id);
        Box::pin(futures::future::ready(Ok(true)))
    }
}

fn command(ids: impl IntoIterator<Item = &'static str>) -> PlanSession {
    PlanSession {
        task_ids: SessionTaskIds::try_new(
            ids.into_iter()
                .map(|id| TaskId::try_new(id).unwrap())
                .collect::<Vec<_>>(),
        )
        .unwrap(),
        pushed_prompt: None,
        snippet_ids: Vec::new(),
        agent: Some(Agent::Codex.into()),
        model_override: None,
        effort: Some(SessionEffort::Max),
    }
}

/// Places every project in the `/work/foo` checkout.
#[derive(Clone, Copy)]
struct FixedCheckout;

impl ProjectWorktreeClient for FixedCheckout {
    type Error = Infallible;

    fn checkout_root(
        &self,
        _directory: &Path,
    ) -> impl Future<Output = Result<PathBuf, Self::Error>> + Send {
        std::future::ready(Ok(PathBuf::from("/work/foo")))
    }
}

struct Accept;

impl ConfirmationClient for Accept {
    type Confirmation = SessionDispatchPreflight;

    fn confirm(
        &mut self,
        _confirmation: SessionDispatchPreflight,
    ) -> futures::future::BoxFuture<'_, Result<bool, ConfirmationClientError>> {
        Box::pin(futures::future::ready(Ok(true)))
    }
}

/// Keeps the preflight it is shown and declines it.
#[derive(Default)]
struct RecordThenDecline {
    preflight: Option<SessionDispatchPreflight>,
}

impl ConfirmationClient for RecordThenDecline {
    type Confirmation = SessionDispatchPreflight;

    fn confirm(
        &mut self,
        confirmation: SessionDispatchPreflight,
    ) -> futures::future::BoxFuture<'_, Result<bool, ConfirmationClientError>> {
        self.preflight = Some(confirmation);
        Box::pin(futures::future::ready(Ok(false)))
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn confirmation_shows_every_task_with_its_heading_in_session_order(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let titled = |id: &str, title: &str| TaskRecord {
        title: title.to_string(),
        ..task_record(id)
    };
    let store = InMemoryStore::default().with_project(
        "foo",
        vec![
            titled("FOO-0001", "first written"),
            titled("FOO-0002", "marked first"),
        ],
    );
    let clients = SessionPlanningClients::new(
        ExistingProjectDirectory,
        TomlSettingsStore::new(None),
        Arc::default(),
        FixedCheckout,
    );
    let mut confirmation = RecordThenDecline::default();

    let dispatched = dispatch_confirmed_session::execute(
        &command(["FOO-0002", "FOO-0001"]),
        &store,
        &crate::support::project_store(&pool),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
        &"3f9c2e".parse()?,
        &mut confirmation,
    )
    .await?;

    assert_eq!(dispatched, DispatchedSession::Aborted);
    let tasks = confirmation
        .preflight
        .map_or_default(|preflight| preflight.confirmation.tasks)
        .into_iter()
        .map(|task| (task.id.to_string(), task.heading.to_string()))
        .collect::<Vec<_>>();
    assert_eq!(
        tasks,
        [
            ("FOO-0002".to_string(), "marked first".to_string()),
            ("FOO-0001".to_string(), "first written".to_string()),
        ]
    );
    Ok(())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn worktree_dispatch_hands_the_worktree_setup_to_the_frontend(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let settings = tempfile::tempdir()?;
    std::fs::write(
        settings.path().join("session.toml"),
        "[worktree.setup]\nfoo = 'just setup'\n",
    )?;
    let clients = SessionPlanningClients::new(
        ExistingProjectDirectory,
        TomlSettingsStore::new(Some(settings.path().join("config.toml"))),
        Arc::default(),
        FixedCheckout,
    );
    let mut command = command(["FOO-0001"]);
    command.snippet_ids = vec!["w".parse()?];

    let dispatched = dispatch_confirmed_session::execute(
        &command,
        &store,
        &crate::support::project_store(&pool),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
        &"3f9c2e".parse()?,
        &mut Accept,
    )
    .await?;

    let DispatchedSession::InlineLaunch { launch, setup, .. } = dispatched else {
        anyhow::bail!("dispatch did not launch inline");
    };
    assert_eq!(launch.project_path.as_ref(), "/work/foo.foo1");
    assert_eq!(setup, Some("just setup".parse()?));
    Ok(())
}

async fn assert_stale_dispatch(
    pool: &sqlx::SqlitePool,
    ids: impl IntoIterator<Item = &'static str>,
    changed: &str,
) {
    insert_project(pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let ids = ids.into_iter().collect::<Vec<_>>();
    let records = ids.iter().copied().map(task_record).collect::<Vec<_>>();
    let command = command(ids.iter().copied());
    let store = InMemoryStore::default().with_project("foo", records);
    let clients = SessionPlanningClients::new(
        ExistingProjectDirectory,
        TomlSettingsStore::new(None),
        Arc::default(),
        FixedCheckout,
    );
    let mut confirmation = EditThenAccept {
        store: store.clone(),
        project: project("FOO", "foo"),
        id: TaskId::try_new(changed).unwrap(),
    };

    let error = dispatch_confirmed_session::execute(
        &command,
        &store,
        &crate::support::project_store(pool),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
        &"3f9c2e".parse().unwrap(),
        &mut confirmation,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        DispatchConfirmedSessionError::Mutation(TaskMutationError::StaleTask { .. })
    ));
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn singleton_dispatch_rejects_a_task_edited_after_preflight(pool: sqlx::SqlitePool) {
    assert_stale_dispatch(&pool, ["FOO-0001"], "FOO-0001").await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn multi_task_dispatch_rejects_all_dispatch_when_one_task_changes(pool: sqlx::SqlitePool) {
    assert_stale_dispatch(&pool, ["FOO-0001", "FOO-0002"], "FOO-0002").await;
}

/// Edits the task while the writer guard is acquired, which only a recheck after locking can see.
struct EditWhileLocking {
    store: InMemoryStore,
    project: Project,
    id: TaskId,
}

impl ConfirmationClient for EditWhileLocking {
    type Confirmation = SessionDispatchPreflight;

    fn confirm(
        &mut self,
        _confirmation: SessionDispatchPreflight,
    ) -> futures::future::BoxFuture<'_, Result<bool, ConfirmationClientError>> {
        Box::pin(futures::future::ready(Ok(true)))
    }

    fn lock_task_writers(
        &mut self,
    ) -> futures::future::BoxFuture<'_, Result<(), ConfirmationClientError>> {
        self.store.externally_edit_task(&self.project, &self.id);
        Box::pin(futures::future::ready(Ok(())))
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn accepted_dispatch_rechecks_revisions_only_after_locking_the_task_writers(
    pool: sqlx::SqlitePool,
) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let clients = SessionPlanningClients::new(
        ExistingProjectDirectory,
        TomlSettingsStore::new(None),
        Arc::default(),
        FixedCheckout,
    );
    let mut confirmation = EditWhileLocking {
        store: store.clone(),
        project: project("FOO", "foo"),
        id: TaskId::try_new("FOO-0001").unwrap(),
    };

    let error = dispatch_confirmed_session::execute(
        &command(["FOO-0001"]),
        &store,
        &crate::support::project_store(&pool),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
        &"3f9c2e".parse().unwrap(),
        &mut confirmation,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        DispatchConfirmedSessionError::Mutation(TaskMutationError::StaleTask { .. })
    ));
}

/// Declines a preflight that an edit has made stale, so any recheck would fail instead of aborting.
struct EditThenDecline {
    store: InMemoryStore,
    project: Project,
    id: TaskId,
    locks: usize,
}

impl ConfirmationClient for EditThenDecline {
    type Confirmation = SessionDispatchPreflight;

    fn confirm(
        &mut self,
        _confirmation: SessionDispatchPreflight,
    ) -> futures::future::BoxFuture<'_, Result<bool, ConfirmationClientError>> {
        self.store.externally_edit_task(&self.project, &self.id);
        Box::pin(futures::future::ready(Ok(false)))
    }

    fn lock_task_writers(
        &mut self,
    ) -> futures::future::BoxFuture<'_, Result<(), ConfirmationClientError>> {
        self.locks += 1;
        Box::pin(futures::future::ready(Ok(())))
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn declined_dispatch_neither_locks_the_task_writers_nor_commits(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let clients = SessionPlanningClients::new(
        ExistingProjectDirectory,
        TomlSettingsStore::new(None),
        Arc::default(),
        FixedCheckout,
    );
    let mut confirmation = EditThenDecline {
        store: store.clone(),
        project: project("FOO", "foo"),
        id: TaskId::try_new("FOO-0001")?,
        locks: 0,
    };

    let dispatched = dispatch_confirmed_session::execute(
        &command(["FOO-0001"]),
        &store,
        &crate::support::project_store(&pool),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
        &"3f9c2e".parse()?,
        &mut confirmation,
    )
    .await?;

    assert!(matches!(dispatched, DispatchedSession::Aborted));
    assert_eq!(confirmation.locks, 0);
    Ok(())
}
