use std::{
    convert::Infallible,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use pwf_application::{
    ports::{project_directory::ProjectDirectoryClient, project_worktree::ProjectWorktreeClient},
    task::{
        claim_task,
        resolve_task_project::ResolveTaskProjectError,
        session::{
            plan_session,
            prepare_session::{self, PrepareSessionError, SessionPlanningClients},
        },
        task_claims::TaskClaims,
    },
};
use pwf_infra::user_settings::TomlSettingsStore;
use pwf_models::{
    project::HomeDirectory,
    session::{Agent, AgentModel, AgentSelection, SessionEffort, SessionTaskIds},
    task::{EffortTier, TaskStatus},
};
use pwf_wire::task::{
    BlockedByIssue, BlockedByResolution, BlockedByStatus, StoredBlockedBy, TaskRecord,
    session::{DryRunSession, PlanSession, SessionWarning},
};

use crate::support::{
    ExistingProjectDirectory, FixedClock, InMemoryStore, insert_project, stored_blocked_by,
    task_record,
};

type TestClients =
    SessionPlanningClients<ExistingProjectDirectory, TomlSettingsStore, NotACheckout>;

fn test_clients(settings: TomlSettingsStore) -> TestClients {
    SessionPlanningClients::new(
        ExistingProjectDirectory,
        settings,
        std::sync::Arc::default(),
        NotACheckout,
    )
}

fn command(model_override: Option<&str>) -> PlanSession {
    PlanSession {
        task_ids: SessionTaskIds::try_new(["FOO-0001".parse().unwrap()]).unwrap(),
        pushed_prompt: None,
        snippet_ids: Vec::new(),
        agent: Some(Agent::Claude.into()),
        model_override: model_override.map(|model| model.parse().unwrap()),
        effort: Some(SessionEffort::Max),
    }
}

async fn planned_model(
    command: &PlanSession,
    store: &InMemoryStore,
    pool: &sqlx::SqlitePool,
    clients: &TestClients,
) -> anyhow::Result<(Option<AgentModel>, SessionEffort)> {
    let resolved = plan(command, store, pool, clients)
        .await?
        .plan
        .launch
        .resolved_agent;
    Ok((resolved.model, resolved.effort))
}

async fn plan(
    command: &PlanSession,
    store: &InMemoryStore,
    pool: &sqlx::SqlitePool,
    clients: &TestClients,
) -> anyhow::Result<DryRunSession> {
    Ok(plan_session::execute(
        command,
        store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &HomeDirectory::new("/home/dev".into()),
        clients,
    )
    .await?)
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn planning_resolves_models_without_using_task_effort(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let record = TaskRecord {
        effort: Some(EffortTier::Highest.to_string()),
        ..task_record("FOO-0001")
    };
    let store = InMemoryStore::default().with_project("foo", vec![record]);
    let clients = test_clients(TomlSettingsStore::new(None));

    for agent in [Agent::Claude, Agent::Codex] {
        let mut default_command = command(None);
        default_command.agent = Some(agent.into());
        let (default_model, effort) = planned_model(&default_command, &store, &pool, &clients)
            .await
            .unwrap();
        let mut explicit_command = command(Some("manual-model"));
        explicit_command.agent = Some(agent.into());
        let (explicit_model, _) = planned_model(&explicit_command, &store, &pool, &clients)
            .await
            .unwrap();

        assert_eq!(default_model, None);
        assert_eq!(
            explicit_model.as_ref().map(AsRef::as_ref),
            Some("manual-model")
        );
        assert_eq!(effort, SessionEffort::Max);
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn planning_prefers_the_resolved_models_effort_over_the_general_default(
    pool: sqlx::SqlitePool,
) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("session.toml"),
        "agent = 'claude'\nmodel = 'fable'\neffort = 'xhigh'\n[model_efforts]\nfable = 'high'\nopus = 'low'\n",
    )
    .unwrap();
    let clients = test_clients(TomlSettingsStore::new(Some(
        directory.path().join("config.toml"),
    )));

    for (agent, model_override, effort_override, expected) in [
        (Agent::Claude, None, None, SessionEffort::High),
        (Agent::Claude, Some("opus"), None, SessionEffort::Low),
        (Agent::Claude, Some("sonnet"), None, SessionEffort::XHigh),
        (
            Agent::Claude,
            None,
            Some(SessionEffort::Max),
            SessionEffort::Max,
        ),
        (Agent::Codex, None, None, SessionEffort::XHigh),
        (Agent::Codex, Some("fable"), None, SessionEffort::High),
    ] {
        let mut command = command(model_override);
        command.agent = Some(agent.into());
        command.effort = effort_override;
        let (_, effort) = planned_model(&command, &store, &pool, &clients)
            .await
            .unwrap();
        assert_eq!(
            effort, expected,
            "{agent} {model_override:?} {effort_override:?}"
        );
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn planning_resolves_accounts_and_keeps_the_configured_model_for_its_agent(
    pool: sqlx::SqlitePool,
) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("session.toml"),
        "agent = 'claude:alt'\nmodel = 'opus'\n[accounts.claude]\nalt = 'claude-alt'\nwrk = 'claude-wrk'\n",
    )
    .unwrap();
    let clients = test_clients(TomlSettingsStore::new(Some(
        directory.path().join("config.toml"),
    )));

    for (selection, account, executable, model) in [
        (None, Some("alt"), "claude-alt", Some("opus")),
        (Some("claude"), None, "claude", Some("opus")),
        (Some("claude:wrk"), Some("wrk"), "claude-wrk", Some("opus")),
        (Some("codex"), None, "codex", None),
    ] {
        let mut command = command(None);
        command.agent = selection.map(|selection| selection.parse::<AgentSelection>().unwrap());
        let dry_run = plan(&command, &store, &pool, &clients).await.unwrap();
        let resolved = dry_run.plan.launch.resolved_agent;
        assert_eq!(
            resolved
                .account
                .as_ref()
                .map(|account| account.name.as_ref()),
            account,
            "{selection:?}"
        );
        assert_eq!(resolved.program(), executable, "{selection:?}");
        assert_eq!(
            resolved.model.as_ref().map(AsRef::as_ref),
            model,
            "{selection:?}"
        );
    }

    for (selection, configured) in [
        ("claude:missing", "configured: alt, wrk"),
        ("codex:alt", "configure it under [accounts.codex]"),
    ] {
        let mut command = command(None);
        command.agent = Some(selection.parse().unwrap());
        let error = plan(&command, &store, &pool, &clients).await.unwrap_err();
        assert!(
            matches!(
                error.downcast_ref(),
                Some(PrepareSessionError::UnknownAccount { .. })
            ),
            "{error}"
        );
        assert!(error.to_string().contains(configured), "{error}");
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn planning_uses_one_compound_identity_and_keeps_task_body_order(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let first = TaskRecord {
        title: "first task".to_string(),
        source: "first task content".to_string(),
        ..task_record("FOO-0001")
    };
    let second = TaskRecord {
        title: "second task".to_string(),
        source: "second task content".to_string(),
        ..task_record("FOO-0002")
    };
    let store = InMemoryStore::default()
        .with_project("foo", vec![first, second])
        .with_failure(crate::support::InMemoryStoreFailure::ListTasks);
    let clients = test_clients(TomlSettingsStore::new(None));
    let mut command = command(None);
    command.task_ids =
        SessionTaskIds::try_new(["FOO-0002".parse().unwrap(), "FOO-0001".parse().unwrap()])
            .unwrap();

    let dry_run = plan_session::execute(
        &command,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
    )
    .await
    .unwrap();
    let launch = dry_run.plan.launch;
    let prompt = launch.prompt.as_ref();

    assert_eq!(launch.title.as_ref(), "foo1,foo2");
    assert_eq!(
        launch
            .task_ids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["FOO-0002", "FOO-0001"]
    );
    assert!(
        prompt.find("second task content").unwrap() < prompt.find("first task content").unwrap()
    );
    assert_eq!(prompt.matches("<pwf_task>\nfile: ").count(), 2);
    Ok(())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn direct_blocker_warnings_include_unresolved_missing_and_malformed_data(
    pool: sqlx::SqlitePool,
) {
    crate::support::insert_unrelated_invalid_project(&pool).await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let clients = test_clients(TomlSettingsStore::new(None));
    insert_project(
        &pool,
        "AUX",
        "paused-project",
        "/projects/paused",
        "/tasks/paused",
        true,
    )
    .await;
    let done = TaskRecord {
        status: TaskStatus::Done,
        ..task_record("AUX-0001")
    };
    let active = task_record("AUX-0002");
    let cancelled = TaskRecord {
        status: TaskStatus::Cancelled,
        ..task_record("AUX-0003")
    };
    let store =
        InMemoryStore::default().with_project("paused-project", vec![done, active, cancelled]);
    let target = TaskRecord {
        blocked_by: stored_blocked_by(&["AUX-0001", "AUX-0002", "AUX-0003", "AUX-9999"]),
        ..task_record("FOO-0001")
    };

    let store = store.with_project("foo", vec![target]);
    let warnings = plan(&command(None), &store, &pool, &clients)
        .await
        .unwrap()
        .warnings;

    assert_eq!(
        warnings,
        [
            SessionWarning::BlockedBy(BlockedByStatus {
                id: "AUX-0002".parse().unwrap(),
                title: Some("tray gui".to_string()),
                resolution: BlockedByResolution::Found(TaskStatus::Active),
            }),
            SessionWarning::BlockedBy(BlockedByStatus {
                id: "AUX-0003".parse().unwrap(),
                title: Some("tray gui".to_string()),
                resolution: BlockedByResolution::Found(TaskStatus::Cancelled),
            }),
            SessionWarning::BlockedBy(BlockedByStatus {
                id: "AUX-9999".parse().unwrap(),
                title: None,
                resolution: BlockedByResolution::Missing,
            }),
        ]
    );

    let malformed = TaskRecord {
        blocked_by: StoredBlockedBy::Malformed {
            raw: "\"[[AUX-0001]]\"".to_string(),
            reason: "expected a sequence".to_string(),
        },
        ..task_record("FOO-0001")
    };
    let path = malformed.locator.clone();
    let store = store.with_project("foo", vec![malformed]);
    assert_eq!(
        plan(&command(None), &store, &pool, &clients)
            .await
            .unwrap()
            .warnings,
        [SessionWarning::BlockedByMetadata(
            BlockedByIssue::Malformed {
                path,
                raw: "\"[[AUX-0001]]\"".to_string(),
                reason: "expected a sequence".to_string(),
            }
        )]
    );
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn planning_classifies_missing_ambiguous_closed_and_invalid_tasks(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let clients = test_clients(TomlSettingsStore::new(None));
    let plan_records = |records| {
        let store = InMemoryStore::default().with_project("foo", records);
        let clients = &clients;
        let pool = pool.clone();
        async move {
            plan_session::execute(
                &command(None),
                &store,
                &pwf_infra::project_store::SqliteProjectStore::new(pool),
                &HomeDirectory::new("/home/dev".into()),
                clients,
            )
            .await
            .unwrap_err()
        }
    };

    let missing = plan_records(vec![]).await;
    assert!(matches!(missing, PrepareSessionError::TaskNotFound { .. }));
    assert_eq!(missing.to_string(), "Task not found: FOO-0001");

    let ambiguous = plan_records(vec![task_record("FOO-0001"), task_record("FOO-0001")]).await;
    assert!(matches!(ambiguous, PrepareSessionError::ReadTask { .. }));
    assert_eq!(
        ambiguous.to_string(),
        "reading task 'FOO-0001' failed: Task id is ambiguous: FOO-0001"
    );

    let done = plan_records(vec![TaskRecord {
        status: TaskStatus::Done,
        ..task_record("FOO-0001")
    }])
    .await;
    assert!(matches!(done, PrepareSessionError::TaskNotActive { .. }));
    assert_eq!(
        done.to_string(),
        "Task 'FOO-0001' is done; only active tasks can start a session"
    );

    let invalid = plan_records(vec![TaskRecord {
        effort: Some("enormous".to_string()),
        ..task_record("FOO-0001")
    }])
    .await;
    assert!(matches!(
        invalid,
        PrepareSessionError::InvalidTaskMetadata(_)
    ));
    assert!(invalid.to_string().contains("FOO-0001"), "{invalid}");
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn planning_accepts_unlinked_active_tasks_with_their_authored_content(
    pool: sqlx::SqlitePool,
) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let record = TaskRecord {
        source: "authored task content".into(),
        ..task_record("FOO-0001")
    };
    let store = InMemoryStore::default().with_project("foo", vec![record]);
    let clients = test_clients(TomlSettingsStore::new(None));
    let planned = plan(&command(None), &store, &pool, &clients).await.unwrap();
    assert!(
        planned
            .plan
            .launch
            .prompt
            .as_ref()
            .contains("authored task content")
    );
    assert_eq!(planned.plan.launch.task_ids, command(None).task_ids);
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn unknown_project_id_preserves_the_resolution_error(pool: sqlx::SqlitePool) {
    let clients = test_clients(TomlSettingsStore::new(None));
    let mut command = command(None);
    command.task_ids = SessionTaskIds::try_new(["XYZ-0001".parse().unwrap()]).unwrap();
    let error = plan_session::execute(
        &command,
        &InMemoryStore::default(),
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        PrepareSessionError::ResolveProject(ResolveTaskProjectError::UnknownProjectId { .. })
    ));
    assert_eq!(
        error.to_string(),
        "Unknown project ID `XYZ` for task XYZ-0001"
    );
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn claimed_tasks_warn_without_blocking_the_plan(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let project_store = pwf_infra::project_store::SqliteProjectStore::new(pool.clone());
    let claims = std::sync::Arc::new(TaskClaims::default());
    claim_task::execute(
        pwf_wire::task::claim::ClaimTask {
            task_id: "FOO-0001".parse()?,
            claimant: pwf_wire::task::claim::Claimant {
                agent: "codex".parse()?,
                box_name: Some("laptop".parse()?),
                session_id: None,
                conversation_id: None,
            },
            takeover: false,
        },
        &store,
        &project_store,
        &FixedClock,
        &claims,
    )
    .await?;
    let clients = SessionPlanningClients::new(
        ExistingProjectDirectory,
        TomlSettingsStore::new(None),
        claims,
        NotACheckout,
    );

    let dry_run = plan_session::execute(
        &command(None),
        &store,
        &project_store,
        &HomeDirectory::new("/home/dev".into()),
        &clients,
    )
    .await?;

    assert!(matches!(
        dry_run.warnings.as_slice(),
        [SessionWarning::Claimed(claim)] if claim.claimant.agent.as_ref() == "codex"
    ));
    Ok(())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_prompt_that_cannot_be_one_process_argument_fails_planning(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let record = TaskRecord {
        source: "x".repeat(pwf_models::session::LAUNCH_PROMPT_BYTES_MAX + 1),
        ..task_record("FOO-0001")
    };
    let store = InMemoryStore::default().with_project("foo", vec![record]);
    let clients = test_clients(TomlSettingsStore::new(None));

    let error = plan_session::execute(
        &command(None),
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
    )
    .await
    .err()
    .unwrap();

    assert!(
        matches!(error, PrepareSessionError::PromptTooLong { bytes } if bytes > pwf_models::session::LAUNCH_PROMPT_BYTES_MAX),
        "{error}"
    );
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_singleton_session_title_uses_the_personal_task_title_separator(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("titles.toml"),
        "[task]\nseparator = \" \"\n",
    )
    .unwrap();
    let clients = test_clients(TomlSettingsStore::new(Some(
        directory.path().join("config.toml"),
    )));

    for agent in [Agent::Claude, Agent::Codex] {
        let mut request = command(None);
        request.agent = Some(agent.into());

        let planned = plan(&request, &store, &pool, &clients).await.unwrap();

        assert!(
            planned.plan.launch.title.as_ref().starts_with("foo1 "),
            "{:?}",
            planned.plan.launch.title
        );
        assert!(
            !planned.plan.launch.title.as_ref().contains("::"),
            "{:?}",
            planned.plan.launch.title
        );
    }
}

/// Reports one fixed checkout for every project.
#[derive(Clone)]
struct FixedCheckout(PathBuf);

impl ProjectWorktreeClient for FixedCheckout {
    type Error = Infallible;

    fn checkout_root(
        &self,
        _directory: &Path,
    ) -> impl Future<Output = Result<PathBuf, Self::Error>> + Send {
        std::future::ready(Ok(self.0.clone()))
    }
}

/// Stands for a source that Git does not recognize as part of a checkout.
#[derive(Clone, Copy)]
struct NotACheckout;

impl ProjectWorktreeClient for NotACheckout {
    type Error = std::io::Error;

    fn checkout_root(
        &self,
        _directory: &Path,
    ) -> impl Future<Output = Result<PathBuf, Self::Error>> + Send {
        std::future::ready(Err(std::io::Error::other("not a git repository")))
    }
}

async fn plan_worktree_session(
    pool: &sqlx::SqlitePool,
    project_directory: impl ProjectDirectoryClient,
    worktrees: impl ProjectWorktreeClient,
) -> Result<DryRunSession, PrepareSessionError> {
    insert_project(pool, "FOO", "foo", "/work/mono/app", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let clients = SessionPlanningClients::new(
        project_directory,
        TomlSettingsStore::new(None),
        std::sync::Arc::default(),
        worktrees,
    );
    let mut command = command(None);
    command.snippet_ids = vec!["w".parse().unwrap()];
    plan_session::execute(
        &command,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
    )
    .await
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_source_nested_in_its_checkout_keeps_its_directory_inside_the_worktree(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    let planned = plan_worktree_session(
        &pool,
        ExistingProjectDirectory,
        FixedCheckout("/work/mono".into()),
    )
    .await?;

    assert_eq!(
        planned.plan.launch.project_path.as_ref(),
        "/work/mono.foo1/app"
    );
    let worktree = planned.plan.worktree.context("missing worktree")?;
    assert_eq!(worktree.path, Path::new("/work/mono.foo1"));
    assert_eq!(worktree.checkout, Path::new("/work/mono"));
    assert_eq!(worktree.branch.as_ref(), "foo1");
    Ok(())
}

/// Reports only the listed directories as present.
#[derive(Clone, Copy)]
struct ExistingDirectories(&'static [&'static str]);

impl ProjectDirectoryClient for ExistingDirectories {
    fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }

    fn is_directory(&self, path: &Path) -> bool {
        self.0.iter().any(|directory| path == Path::new(directory))
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_new_worktree_sits_beside_its_checkout(pool: sqlx::SqlitePool) -> anyhow::Result<()> {
    let planned = plan_worktree_session(
        &pool,
        ExistingDirectories(&["/work/mono/app"]),
        FixedCheckout("/work/mono".into()),
    )
    .await?;

    let worktree = planned.plan.worktree.context("missing worktree")?;
    assert_eq!(worktree.path, Path::new("/work/mono.foo1"));
    assert!(!worktree.exists);
    Ok(())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_worktree_left_in_the_earlier_container_is_reused(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    let planned = plan_worktree_session(
        &pool,
        ExistingDirectories(&["/work/mono/app", "/work/mono.worktrees/foo1"]),
        FixedCheckout("/work/mono".into()),
    )
    .await?;

    assert_eq!(
        planned.plan.launch.project_path.as_ref(),
        "/work/mono.worktrees/foo1/app"
    );
    let worktree = planned.plan.worktree.context("missing worktree")?;
    assert_eq!(worktree.path, Path::new("/work/mono.worktrees/foo1"));
    assert!(worktree.exists);
    Ok(())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_source_outside_its_reported_checkout_fails_instead_of_losing_its_directory(
    pool: sqlx::SqlitePool,
) {
    let error = plan_worktree_session(
        &pool,
        ExistingProjectDirectory,
        FixedCheckout("/elsewhere/repo".into()),
    )
    .await
    .unwrap_err();

    assert!(matches!(error, PrepareSessionError::Worktree { .. }));
    assert!(
        error.to_string().contains("outside its checkout"),
        "{error}"
    );
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_worktree_session_fails_planning_when_the_source_has_no_checkout(pool: sqlx::SqlitePool) {
    let error = plan_worktree_session(&pool, ExistingProjectDirectory, NotACheckout)
        .await
        .unwrap_err();

    assert!(matches!(error, PrepareSessionError::Worktree { .. }));
    assert!(
        error.to_string().contains("not a git repository"),
        "{error}"
    );
}

/// Resolves the source into a checkout whose directory name is not valid Unicode.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct NonUnicodeCheckoutDirectory;

#[cfg(unix)]
impl NonUnicodeCheckoutDirectory {
    fn checkout() -> PathBuf {
        use std::os::unix::ffi::OsStringExt as _;

        std::ffi::OsString::from_vec(b"/work/mon\xff".to_vec()).into()
    }
}

#[cfg(unix)]
impl ProjectDirectoryClient for NonUnicodeCheckoutDirectory {
    fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
        Ok(if path.ends_with("app") {
            Self::checkout().join("app")
        } else {
            Self::checkout()
        })
    }

    fn is_directory(&self, _: &Path) -> bool {
        true
    }
}

#[cfg(unix)]
#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_non_unicode_checkout_name_fails_planning_instead_of_changing_the_path(
    pool: sqlx::SqlitePool,
) {
    let error = plan_worktree_session(
        &pool,
        NonUnicodeCheckoutDirectory,
        FixedCheckout(NonUnicodeCheckoutDirectory::checkout()),
    )
    .await
    .unwrap_err();

    assert!(matches!(error, PrepareSessionError::Worktree { .. }));
    assert!(error.to_string().contains("not valid Unicode"), "{error}");
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn an_unknown_snippet_fails_before_any_project_or_task_read(pool: sqlx::SqlitePool) {
    let clients = test_clients(TomlSettingsStore::new(None));
    let mut command = command(None);
    command.snippet_ids = vec!["missing".parse().unwrap(), "w".parse().unwrap()];
    let store =
        InMemoryStore::default().with_failure(crate::support::InMemoryStoreFailure::ReadTaskRecord);

    let error = plan_session::execute(
        &command,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &HomeDirectory::new("/home/dev".into()),
        &clients,
    )
    .await
    .unwrap_err();

    assert!(
        matches!(error, PrepareSessionError::UnknownSnippet { .. }),
        "{error}"
    );
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn confirmation_reports_a_pushed_prompt_only_when_the_user_pushed_one(
    pool: sqlx::SqlitePool,
) -> anyhow::Result<()> {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_project("foo", vec![task_record("FOO-0001")]);
    let directory = tempfile::tempdir()?;
    std::fs::write(
        directory.path().join("session.toml"),
        "[snippets]\ng = 'grill me.'\n",
    )?;
    let clients = test_clients(TomlSettingsStore::new(Some(
        directory.path().join("config.toml"),
    )));
    let project_store = pwf_infra::project_store::SqliteProjectStore::new(pool.clone());
    let home = HomeDirectory::new("/home/dev".into());

    let mut snippet_only = command(None);
    snippet_only.snippet_ids = vec!["g".parse()?];
    let prepared =
        prepare_session::execute(&snippet_only, &store, &project_store, &home, &clients).await?;
    assert!(!prepared.confirmation.has_pushed_prompt);
    assert!(prepared.plan.launch.prompt.as_ref().contains("grill me."));

    let mut pushed = command(None);
    pushed.pushed_prompt = Some("extra context".parse()?);
    let prepared =
        prepare_session::execute(&pushed, &store, &project_store, &home, &clients).await?;
    assert!(prepared.confirmation.has_pushed_prompt);
    Ok(())
}
