use std::convert::Infallible;

use pwf_application::{
    ports::{
        project_task_location::ProjectTaskLocationClient,
        user_settings::{UserSettingsLoadError, UserSettingsReader},
    },
    task::{list_tasks, list_tasks::ListTasksError, task_claims::TaskClaims},
};
use pwf_models::{
    project::{Project, ProjectName},
    settings::UserSettings,
    task::{
        EffortTier, PriorityTier, TaskId, TaskStatus, TaskTags,
        order::{OrderDirection, OrderField, OrderSpec},
    },
};
use pwf_wire::task::{
    BlockedByResolution, BlockedByStatus, ListDetail, ListTasks, ListedTask, ListedTasks,
    ProjectTaskPath, RawTaskTags, StatusFilter, TaskFilePath, TaskListFolding, TaskListLimit,
    TaskListRow, TaskPageSize, TaskRecord,
};

use crate::support::{
    InMemoryStore, insert_project, project, stored_blocked_by, task_record, task_timestamp,
};

#[derive(Clone, Default)]
struct FixedSettings(UserSettings);

impl UserSettingsReader for FixedSettings {
    fn load(&self) -> Result<UserSettings, UserSettingsLoadError> {
        Ok(self.0.clone())
    }
}

impl ProjectTaskLocationClient for InMemoryStore {
    type Error = Infallible;

    fn project_task_path(&self, project: &Project) -> Result<ProjectTaskPath, Self::Error> {
        Ok(ProjectTaskPath::new(
            std::path::Path::new("/tasks").join(project.title.as_ref()),
        ))
    }
}

fn record(id: &str) -> TaskRecord {
    TaskRecord {
        title: id.to_string(),
        created_at: Some(task_timestamp("2026-07-07T12:34:56Z")),
        source: String::new(),
        locator: TaskFilePath::new(format!("/notes/foo/{id}.md").into()),
        ..task_record(id)
    }
}

fn in_project(project: &'static str, task: TaskRecord) -> (&'static str, TaskRecord) {
    (project, task)
}

fn store_and_registry(tasks: &[(&'static str, TaskRecord)]) -> (InMemoryStore, Vec<Project>) {
    let mut store = InMemoryStore::default();
    let mut projects: Vec<&'static str> = tasks.iter().map(|(project, _)| *project).collect();
    projects.sort_unstable();
    projects.dedup();
    for project in &projects {
        let staged: Vec<TaskRecord> = tasks
            .iter()
            .filter(|(candidate, _)| candidate == project)
            .map(|(_, task)| task.clone())
            .collect();
        store = store.with_project(project, staged);
    }
    let registry = projects
        .iter()
        .map(|name| project(project_id_for_name(name), name))
        .collect();
    (store, registry)
}

fn project_id_for_name(name: &str) -> &'static str {
    if name == "foo" { "FOO" } else { "AUX" }
}

fn foo_store(tasks: Vec<TaskRecord>) -> (InMemoryStore, Vec<Project>) {
    let staged: Vec<(&'static str, TaskRecord)> =
        tasks.into_iter().map(|task| ("foo", task)).collect();
    store_and_registry(&staged)
}

fn blocked_by_registry() -> Vec<Project> {
    vec![project("FOO", "foo"), project("AUX", "companion-project")]
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn selected_long_list_resolves_blockers_from_paused_projects(pool: sqlx::SqlitePool) {
    crate::support::insert_unrelated_invalid_project(&pool).await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    insert_project(
        &pool,
        "AUX",
        "companion-project",
        "/work/companion-project",
        "/tasks/companion-project",
        true,
    )
    .await;
    insert_project(
        &pool,
        "ALT",
        "unrelated",
        "/work/unrelated",
        "/missing/unrelated",
        false,
    )
    .await;

    let dependent = TaskRecord {
        blocked_by: stored_blocked_by(&["AUX-0014"]),
        ..record("FOO-0001")
    };
    let blocking_task = TaskRecord {
        status: TaskStatus::Done,
        ..record("AUX-0014")
    };
    let store = InMemoryStore::default()
        .with_project("foo", vec![dependent])
        .with_project("companion-project", vec![blocking_task]);
    let query = ListTasks {
        project_id: Some("foo".parse().unwrap()),
        detail: ListDetail::Detailed,
        ..default_query()
    };

    let result = list_tasks::execute(
        &query,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
        &list_tasks::ListTasksSnapshots::default(),
        &FixedSettings::default(),
        &TaskClaims::default(),
    )
    .await
    .unwrap();

    assert_eq!(
        flat(&result)[0]
            .details
            .as_ref()
            .unwrap()
            .blocked_by_statuses,
        [BlockedByStatus {
            id: TaskId::try_new("AUX-0014").unwrap(),
            title: Some("AUX-0014".to_string()),
            resolution: BlockedByResolution::Found(TaskStatus::Done),
        }]
    );
}

async fn run(
    store: &InMemoryStore,
    registry: &[Project],
    query: &ListTasks,
) -> Result<ListedTasks, ListTasksError> {
    run_with_snapshots(
        store,
        registry,
        query,
        &list_tasks::ListTasksSnapshots::default(),
    )
    .await
}

async fn run_with_snapshots(
    store: &InMemoryStore,
    registry: &[Project],
    query: &ListTasks,
    snapshots: &list_tasks::ListTasksSnapshots,
) -> Result<ListedTasks, ListTasksError> {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    pwf_infra::database::FIXTURE_MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    for project in registry {
        insert_project(
            &pool,
            project.id.as_ref(),
            project.title.as_ref(),
            project.source.as_ref().unwrap().value().as_ref(),
            project.tasks.path().as_ref(),
            project.is_paused,
        )
        .await;
    }
    list_tasks::execute(
        query,
        store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
        snapshots,
        &FixedSettings::default(),
        &TaskClaims::default(),
    )
    .await
}

fn effort_task(id: &str, effort: &str) -> TaskRecord {
    TaskRecord {
        effort: Some(effort.to_string()),
        ..record(id)
    }
}

fn priority_task(id: &str, priority: &str) -> TaskRecord {
    TaskRecord {
        priority: Some(priority.to_string()),
        ..record(id)
    }
}

fn tagged_task(id: &str, tags: &str) -> TaskRecord {
    TaskRecord {
        tags: Some(RawTaskTags::new(tags)),
        ..record(id)
    }
}

fn requested_tags(raw: &str) -> Option<TaskTags> {
    TaskTags::from_inputs(&[raw.parse().unwrap()])
}

fn dated_task(id: &str, created_date: &str) -> TaskRecord {
    TaskRecord {
        created_at: Some(task_timestamp(format!("{created_date}T00:00:00Z"))),
        ..record(id)
    }
}

fn default_query() -> ListTasks {
    ListTasks {
        include_paused_projects: false,
        project_scope: None,
        project_id: None,
        all: false,
        number: TaskListLimit::try_new(100_000).ok(),
        effort: None,
        priority: None,
        tags: None,
        order: None,
        status: None,
        detail: ListDetail::Summary,
        page_size: None,
        page_token: None,
        task_ids: None,
        folding: TaskListFolding::Flat,
        group: None,
    }
}

#[tokio::test]
async fn task_id_restrictions_keep_only_the_listed_tasks() -> Result<(), ListTasksError> {
    let (store, registry) = foo_store(vec![record("FOO-0001"), record("FOO-0002")]);
    let mut query = default_query();
    query.task_ids = Some(std::collections::BTreeSet::from([
        pwf_models::task::TaskId::try_new("FOO-0002").unwrap(),
    ]));

    let listed = run(&store, &registry, &query).await?;
    assert_eq!(listed_ids(&listed), ["FOO-0002"]);
    Ok(())
}

#[tokio::test]
async fn content_lists_recheck_fresh_filters_without_refilling() {
    let tasks: Vec<_> = ["FOO-0004", "FOO-0003", "FOO-0002", "FOO-0001"]
        .map(|id| TaskRecord {
            effort: Some("high".to_string()),
            tags: Some(RawTaskTags::new("[rust, sqlite]")),
            ..record(id)
        })
        .into();
    let selected = &tasks[0];
    let cases = [
        (
            "status",
            Some(TaskRecord {
                status: TaskStatus::Done,
                ..selected.clone()
            }),
        ),
        (
            "effort",
            Some(TaskRecord {
                effort: Some("low".to_string()),
                ..selected.clone()
            }),
        ),
        (
            "priority",
            Some(TaskRecord {
                priority: Some("high".to_string()),
                ..selected.clone()
            }),
        ),
        (
            "tags",
            Some(TaskRecord {
                tags: Some(RawTaskTags::new("[rust]")),
                ..selected.clone()
            }),
        ),
        (
            "absent tags",
            Some(TaskRecord {
                tags: None,
                ..selected.clone()
            }),
        ),
        ("missing", None),
    ];
    for detail in [ListDetail::Preview, ListDetail::Detailed] {
        for (changed, fresh) in &cases {
            let (store, registry) = foo_store(tasks.clone());
            let store = store.with_record_read("FOO-0004", Ok(fresh.clone()));
            let query = ListTasks {
                detail,
                number: TaskListLimit::try_new(2).ok(),
                effort: Some(EffortTier::High),
                priority: Some(UserSettings::default().default_priority()),
                tags: requested_tags("rust,sqlite"),
                task_ids: Some(
                    ["FOO-0004", "FOO-0003", "FOO-0002"]
                        .map(|id| id.parse().unwrap())
                        .into(),
                ),
                ..default_query()
            };
            let result = run(&store, &registry, &query).await.unwrap();
            assert_eq!(listed_ids(&result), ["FOO-0003"], "{detail:?}, {changed}");
            assert_eq!(result.hidden, 1, "{detail:?}, {changed}");
            assert_eq!(result.next_page_token, None);
            assert_eq!(
                store.record_reads(),
                ["FOO-0004", "FOO-0003"].map(|id| id.parse::<TaskId>().unwrap()),
                "{detail:?}, {changed}"
            );
            assert_eq!(flat(&result)[0].priority, query.priority);
        }
    }
}

#[tokio::test]
async fn content_lists_keep_summary_order_and_snapshot_fresh_contents() {
    for detail in [ListDetail::Preview, ListDetail::Detailed] {
        let (store, registry) = foo_store(vec![
            TaskRecord {
                title: "A".to_string(),
                ..record("FOO-0001")
            },
            TaskRecord {
                title: "B".to_string(),
                ..record("FOO-0002")
            },
        ]);
        let first_fresh = TaskRecord {
            title: "Z".to_string(),
            body: "fresh first body".to_string(),
            source: "fresh first source".to_string(),
            ..record("FOO-0001")
        };
        let second_fresh = TaskRecord {
            body: "fresh second body".to_string(),
            source: "fresh second source".to_string(),
            ..record("FOO-0002")
        };
        let store = store
            .with_record_read("FOO-0001", Ok(Some(first_fresh.clone())))
            .with_record_read("FOO-0002", Ok(Some(second_fresh.clone())));
        let snapshots = list_tasks::ListTasksSnapshots::default();
        let mut query = ListTasks {
            detail,
            order: Some("title:asc".parse().unwrap()),
            page_size: TaskPageSize::try_new(1).ok(),
            ..default_query()
        };
        let first = run_with_snapshots(&store, &registry, &query, &snapshots)
            .await
            .unwrap();
        assert_eq!(listed_ids(&first), ["FOO-0001"]);
        let first_tasks = flat(&first);
        assert_eq!(first_tasks[0].heading.as_ref(), "Z");
        assert_eq!(
            first_tasks[0].details.as_ref().unwrap().body.as_ref(),
            first_fresh.body
        );
        query.page_token = Some(first.next_page_token.unwrap());
        let store = store.with_record_read("FOO-0002", Ok(None));
        let second = run_with_snapshots(&store, &registry, &query, &snapshots)
            .await
            .unwrap();
        assert_eq!(listed_ids(&second), ["FOO-0002"]);
        let second_tasks = flat(&second);
        let details = second_tasks[0].details.as_ref().unwrap();
        assert_eq!(details.body.as_ref(), second_fresh.body);
        assert_eq!(
            details.source.as_ref(),
            (detail == ListDetail::Detailed).then_some(&second_fresh.source)
        );
        assert_eq!(
            store.record_reads(),
            ["FOO-0001", "FOO-0002"].map(|id| id.parse::<TaskId>().unwrap())
        );
    }
}

#[tokio::test]
async fn content_lists_propagate_selected_read_and_metadata_errors() {
    use crate::support::InMemoryStoreError;

    for detail in [ListDetail::Preview, ListDetail::Detailed] {
        let query = ListTasks {
            detail,
            tags: requested_tags("rust"),
            ..default_query()
        };
        let (store, registry) = foo_store(vec![tagged_task("FOO-0001", "[rust]")]);
        let store = store.with_record_read(
            "FOO-0001",
            Err(InMemoryStoreError::Injected {
                operation: "task-read",
            }),
        );
        assert!(matches!(
            run(&store, &registry, &query).await,
            Err(ListTasksError::ReadStore(_))
        ));
        let store =
            store.with_record_read("FOO-0001", Ok(Some(tagged_task("FOO-0001", "corrupt"))));
        assert!(matches!(
            run(&store, &registry, &query).await,
            Err(ListTasksError::InvalidTags { .. })
        ));
        let store = store.with_record_read(
            "FOO-0001",
            Ok(Some(TaskRecord {
                status: TaskStatus::Done,
                ..tagged_task("FOO-0001", "corrupt")
            })),
        );
        assert_eq!(run(&store, &registry, &query).await.unwrap().rows, []);
    }
}

#[tokio::test]
async fn pagination_returns_stable_nonoverlapping_pages() -> Result<(), ListTasksError> {
    let snapshots = list_tasks::ListTasksSnapshots::default();
    let (store, registry) = foo_store(vec![
        record("FOO-0003"),
        record("FOO-0001"),
        record("FOO-0002"),
    ]);
    let mut query = default_query();
    query.order = Some(OrderSpec {
        field: OrderField::Id,
        direction: OrderDirection::Asc,
    });
    query.page_size = TaskPageSize::try_new(2).ok();

    let first = run_with_snapshots(&store, &registry, &query, &snapshots).await?;
    assert_eq!(listed_ids(&first), ["FOO-0001", "FOO-0002"]);
    let token = first
        .next_page_token
        .ok_or(ListTasksError::InvalidPageToken {
            reason: "first page did not continue",
        })?;

    query.page_token = Some(token);
    let second = run_with_snapshots(&store, &registry, &query, &snapshots).await?;
    assert_eq!(listed_ids(&second), ["FOO-0003"]);
    assert_eq!(second.next_page_token, None);
    Ok(())
}

#[tokio::test]
async fn pagination_token_is_bound_to_the_resolved_query() {
    let (store, registry) = foo_store(vec![
        record("FOO-0001"),
        record("FOO-0002"),
        record("FOO-0003"),
    ]);
    let mut query = default_query();
    query.order = Some(OrderSpec {
        field: OrderField::Id,
        direction: OrderDirection::Asc,
    });
    query.page_size = TaskPageSize::try_new(1).ok();
    let first = run(&store, &registry, &query).await.unwrap();

    query.page_token = first.next_page_token;
    query.order = Some(OrderSpec {
        field: OrderField::Id,
        direction: OrderDirection::Desc,
    });
    let error = run(&store, &registry, &query).await.unwrap_err();

    assert!(matches!(
        error,
        ListTasksError::InvalidPageToken {
            reason: "filters or ordering changed"
        }
    ));
}

#[tokio::test]
async fn pagination_rejects_changing_paused_project_visibility() {
    let (store, registry) = foo_store(vec![record("FOO-0001"), record("FOO-0002")]);
    let mut query = default_query();
    query.page_size = TaskPageSize::try_new(1).ok();
    query.page_token = run(&store, &registry, &query)
        .await
        .unwrap()
        .next_page_token;
    query.include_paused_projects = true;
    assert!(matches!(
        run(&store, &registry, &query).await.unwrap_err(),
        ListTasksError::InvalidPageToken {
            reason: "filters or ordering changed"
        }
    ));
}

fn listed_ids(result: &ListedTasks) -> Vec<&str> {
    result.rows.iter().map(|row| row.key().as_ref()).collect()
}

fn flat(result: &ListedTasks) -> Vec<ListedTask> {
    result
        .rows
        .iter()
        .cloned()
        .flat_map(TaskListRow::into_tasks)
        .collect()
}

async fn assert_filter_ids(
    store: &InMemoryStore,
    registry: &[Project],
    status: StatusFilter,
    expected: &[&str],
) {
    let got = run(
        store,
        registry,
        &ListTasks {
            status: Some(status),
            ..default_query()
        },
    )
    .await
    .unwrap();
    assert_eq!(listed_ids(&got), expected);
}

#[tokio::test]
async fn long_list_projects_done_active_and_missing_blocked_by_statuses() {
    let dependent = TaskRecord {
        blocked_by: stored_blocked_by(&["AUX-0014", "AUX-0015", "AUX-9999"]),
        ..record("FOO-0001")
    };
    let done = TaskRecord {
        status: TaskStatus::Done,
        ..record("AUX-0014")
    };
    let active = record("AUX-0015");
    let store = InMemoryStore::default()
        .with_project("foo", vec![dependent])
        .with_project("companion-project", vec![done, active]);

    let got = run(
        &store,
        &blocked_by_registry(),
        &ListTasks {
            project_id: Some("foo".parse().unwrap()),
            detail: ListDetail::Detailed,
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(
        flat(&got)[0].details.as_ref().unwrap().blocked_by_statuses,
        [
            BlockedByStatus {
                id: TaskId::try_new("AUX-0014").unwrap(),
                title: Some("AUX-0014".to_string()),
                resolution: BlockedByResolution::Found(TaskStatus::Done),
            },
            BlockedByStatus {
                id: TaskId::try_new("AUX-0015").unwrap(),
                title: Some("AUX-0015".to_string()),
                resolution: BlockedByResolution::Found(TaskStatus::Active),
            },
            BlockedByStatus {
                id: TaskId::try_new("AUX-9999").unwrap(),
                title: None,
                resolution: BlockedByResolution::Missing,
            },
        ]
    );
}

#[tokio::test]
async fn long_list_reports_absent_blocker_notes_as_missing() {
    let dependent = TaskRecord {
        blocked_by: stored_blocked_by(&["AUX-0014"]),
        ..record("FOO-0001")
    };
    let store = InMemoryStore::default()
        .with_project("foo", vec![dependent])
        .with_project("companion-project", vec![]);

    let got = run(
        &store,
        &blocked_by_registry(),
        &ListTasks {
            project_id: Some("foo".parse().unwrap()),
            detail: ListDetail::Detailed,
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(
        flat(&got)[0].details.as_ref().unwrap().blocked_by_statuses,
        [BlockedByStatus {
            id: TaskId::try_new("AUX-0014").unwrap(),
            title: None,
            resolution: BlockedByResolution::Missing,
        }]
    );
}

#[tokio::test]
async fn list_filters_active_only() {
    let done = TaskRecord {
        status: TaskStatus::Done,
        ..record("FOO-0002")
    };
    let cancelled = TaskRecord {
        status: TaskStatus::Cancelled,
        ..record("FOO-0003")
    };
    let backlog = TaskRecord {
        status: TaskStatus::Backlog,
        ..record("FOO-0004")
    };
    let (store, registry) = foo_store(vec![record("FOO-0001"), done, cancelled, backlog]);

    let got = run(&store, &registry, &default_query()).await.unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0001"]);
}

#[tokio::test]
async fn status_filter_defaults_to_active_and_includes_exact_or_all() {
    assert_eq!(
        StatusFilter::default(),
        StatusFilter::Exact(TaskStatus::Active)
    );
    let done = StatusFilter::Exact(TaskStatus::Done);
    assert!(done.includes(TaskStatus::Done));
    assert!(!done.includes(TaskStatus::Active));
    assert!(
        [
            TaskStatus::Active,
            TaskStatus::Backlog,
            TaskStatus::Done,
            TaskStatus::Cancelled
        ]
        .into_iter()
        .all(|status| StatusFilter::All.includes(status))
    );
}

#[tokio::test]
async fn list_status_filter_selects_exact_statuses_and_all() {
    let done = TaskRecord {
        status: TaskStatus::Done,
        ..record("FOO-0002")
    };
    let cancelled = TaskRecord {
        status: TaskStatus::Cancelled,
        ..record("FOO-0003")
    };
    let backlog = TaskRecord {
        status: TaskStatus::Backlog,
        ..record("FOO-0004")
    };
    let (store, registry) = foo_store(vec![record("FOO-0001"), done, cancelled, backlog]);

    assert_filter_ids(
        &store,
        &registry,
        StatusFilter::Exact(TaskStatus::Active),
        &["FOO-0001"],
    )
    .await;
    assert_filter_ids(
        &store,
        &registry,
        StatusFilter::Exact(TaskStatus::Done),
        &["FOO-0002"],
    )
    .await;
    assert_filter_ids(
        &store,
        &registry,
        StatusFilter::Exact(TaskStatus::Cancelled),
        &["FOO-0003"],
    )
    .await;

    assert_filter_ids(
        &store,
        &registry,
        StatusFilter::Exact(TaskStatus::Backlog),
        &["FOO-0004"],
    )
    .await;

    let all = run(
        &store,
        &registry,
        &ListTasks {
            status: Some(StatusFilter::All),
            ..default_query()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        listed_ids(&all),
        ["FOO-0001", "FOO-0004", "FOO-0003", "FOO-0002"]
    );
}

#[tokio::test]
async fn note_backed_active_tasks_are_included_in_active_and_all_lists() {
    let (store, registry) = foo_store(vec![record("FOO-0001"), record("FOO-0002")]);

    assert_filter_ids(
        &store,
        &registry,
        StatusFilter::Exact(TaskStatus::Active),
        &["FOO-0002", "FOO-0001"],
    )
    .await;
    assert_filter_ids(
        &store,
        &registry,
        StatusFilter::All,
        &["FOO-0002", "FOO-0001"],
    )
    .await;
}

#[tokio::test]
async fn status_filter_applies_before_cap_and_hidden_count() {
    let active = TaskRecord {
        created_at: Some(task_timestamp("2026-07-09T12:34:56Z")),
        ..record("FOO-0009")
    };
    let done_newer = TaskRecord {
        status: TaskStatus::Done,
        created_at: Some(task_timestamp("2026-07-08T12:34:56Z")),
        ..record("FOO-0002")
    };
    let done_older = TaskRecord {
        status: TaskStatus::Done,
        created_at: Some(task_timestamp("2026-07-07T12:34:56Z")),
        ..record("FOO-0001")
    };
    let (store, registry) = foo_store(vec![active, done_newer, done_older]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            number: TaskListLimit::try_new(1).ok(),
            status: Some(StatusFilter::Exact(TaskStatus::Done)),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0002"]);
    assert_eq!(got.hidden, 1);
}

#[tokio::test]
async fn effort_filter_matches_exact_tier_only() {
    let (store, registry) = foo_store(vec![
        effort_task("FOO-0003", "high"),
        effort_task("FOO-0002", "medium"),
        record("FOO-0001"),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            effort: Some(EffortTier::High),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0003"]);
}

#[tokio::test]
async fn priority_filter_matches_exact_tier_only() {
    let (store, registry) = foo_store(vec![
        priority_task("FOO-0003", "highest"),
        priority_task("FOO-0002", "medium"),
        record("FOO-0001"),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            priority: Some(PriorityTier::Highest),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0003"]);
}

#[tokio::test]
async fn stored_effort_trims_valid_names() {
    let (store, registry) = foo_store(vec![effort_task("FOO-0003", " high ")]);

    let matched = run(
        &store,
        &registry,
        &ListTasks {
            effort: Some(EffortTier::High),
            ..default_query()
        },
    )
    .await
    .unwrap();
    assert_eq!(listed_ids(&matched), ["FOO-0003"]);
}

#[tokio::test]
async fn invalid_stored_effort_fails_at_the_list_boundary() {
    let (store, registry) = foo_store(vec![effort_task("FOO-0002", "3")]);

    let error = run(&store, &registry, &default_query()).await.unwrap_err();

    assert!(matches!(
        error,
        ListTasksError::InvalidTaskProjection { .. }
    ));
    assert!(error.to_string().contains("invalid effort value \"3\""));
}

#[tokio::test]
async fn tag_filter_requires_every_requested_tag() {
    let (store, registry) = foo_store(vec![
        tagged_task("FOO-0004", "[sqlite_tools, godot]"),
        tagged_task("FOO-0003", "[sqlite, godot]"),
        tagged_task("FOO-0002", "[sqlite]"),
        record("FOO-0001"),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            tags: requested_tags("SQLite,godot"),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0003"]);
}

#[tokio::test]
async fn corrupt_tags_fail_only_when_a_tag_filter_is_requested() {
    let (store, registry) = foo_store(vec![tagged_task("FOO-0001", "sqlite, godot")]);
    assert!(run(&store, &registry, &default_query()).await.is_ok());

    let error = run(
        &store,
        &registry,
        &ListTasks {
            tags: requested_tags("sqlite"),
            ..default_query()
        },
    )
    .await
    .unwrap_err();

    let invalid_tags = match error {
        ListTasksError::InvalidTags { id, source } => Some((id, source)),
        _ => None,
    };
    assert!(invalid_tags.is_some());
    let (id, source) = invalid_tags.unwrap();
    assert_eq!(id.as_ref(), "FOO-0001");
    assert_eq!(source.raw(), "sqlite, godot");
}

#[tokio::test]
async fn status_and_effort_filters_exclude_corrupt_tags_before_parsing() {
    let (store, registry) = foo_store(vec![
        TaskRecord {
            status: TaskStatus::Done,
            ..tagged_task("FOO-0003", "corrupt")
        },
        TaskRecord {
            effort: Some("medium".parse().unwrap()),
            ..tagged_task("FOO-0002", "also corrupt")
        },
        TaskRecord {
            effort: Some("high".parse().unwrap()),
            ..tagged_task("FOO-0001", "[sqlite]")
        },
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            effort: Some(EffortTier::High),
            tags: requested_tags("sqlite"),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0001"]);
}

#[tokio::test]
async fn tag_filter_applies_before_cap_and_hidden_count() {
    let (store, registry) = foo_store(vec![
        record("FOO-9999"),
        tagged_task("FOO-0002", "[sqlite]"),
        tagged_task("FOO-0001", "[sqlite]"),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            number: TaskListLimit::try_new(1).ok(),
            tags: requested_tags("sqlite"),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0002"]);
    assert_eq!(got.hidden, 1);
}

#[tokio::test]
async fn id_desc_is_default_and_flat_across_projects() {
    let (store, registry) = store_and_registry(&[
        in_project("foo", dated_task("FOO-0001", "2026-01-01")),
        in_project("companion-project", dated_task("AUX-0001", "2026-03-01")),
    ]);

    let got = run(&store, &registry, &default_query()).await.unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0001", "AUX-0001"]);
}

#[tokio::test]
async fn created_asc_orders_oldest_first() {
    let (store, registry) = foo_store(vec![
        dated_task("FOO-0001", "2026-01-01"),
        dated_task("FOO-0002", "2026-03-01"),
        dated_task("FOO-0003", "2026-02-01"),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            order: Some(OrderSpec {
                field: OrderField::Created,
                direction: OrderDirection::Asc,
            }),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0001", "FOO-0003", "FOO-0002"]);
}

#[tokio::test]
async fn id_desc_is_flat_across_projects() {
    let (store, registry) = store_and_registry(&[
        in_project("companion-project", record("AUX-0001")),
        in_project("foo", record("FOO-0099")),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            order: Some(OrderSpec {
                field: OrderField::Id,
                direction: OrderDirection::Desc,
            }),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0099", "AUX-0001"]);
}

#[tokio::test]
async fn project_id_order_groups_projects_and_orders_ids_descending() {
    let (store, registry) = store_and_registry(&[
        in_project("foo", record("FOO-9999")),
        in_project("companion-project", record("AUX-0001")),
        in_project("companion-project", record("AUX-0002")),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            order: Some(OrderSpec {
                field: OrderField::ProjectId,
                direction: OrderDirection::Asc,
            }),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["AUX-0002", "AUX-0001", "FOO-9999"]);
}

#[tokio::test]
async fn all_widens_status_and_uncaps_while_default_lists_active_tasks() {
    let mut records: Vec<_> = (1..=12).map(|n| record(&format!("FOO-{n:04}"))).collect();
    records.push(TaskRecord {
        status: TaskStatus::Done,
        ..record("FOO-0013")
    });
    records.push(TaskRecord {
        status: TaskStatus::Cancelled,
        ..record("FOO-0014")
    });
    let (store, registry) = foo_store(records);

    let all = run(
        &store,
        &registry,
        &ListTasks {
            all: true,
            number: None,
            ..default_query()
        },
    )
    .await
    .unwrap();
    assert_eq!(all.rows.len(), 14);
    assert_eq!(&listed_ids(&all)[..2], ["FOO-0012", "FOO-0011"]);
    assert_eq!(&listed_ids(&all)[12..], ["FOO-0014", "FOO-0013"]);
    assert_eq!(all.hidden, 0);
    assert_eq!(all.status_filter, StatusFilter::All);

    let capped = run(
        &store,
        &registry,
        &ListTasks {
            number: None,
            ..default_query()
        },
    )
    .await
    .unwrap();
    assert_eq!(capped.rows.len(), 10);
    assert_eq!(capped.hidden, 2);
    assert_eq!(capped.status_filter, StatusFilter::default());
}

#[tokio::test]
async fn only_project_scans_just_that_project() {
    let (store, registry) = store_and_registry(&[
        in_project("foo", record("FOO-0001")),
        in_project("companion-project", record("AUX-0001")),
    ]);

    let got = run(
        &store,
        &registry,
        &ListTasks {
            project_id: Some("foo".parse().unwrap()),
            ..default_query()
        },
    )
    .await
    .unwrap();

    assert_eq!(listed_ids(&got), ["FOO-0001"]);
    assert_eq!(got.project, Some(ProjectName::try_new("foo").unwrap()));
    assert_eq!(
        got.project_task_path,
        Some(ProjectTaskPath::new("/tasks/foo".into()))
    );
}

#[tokio::test]
async fn new_sorts_use_tier_order_title_text_and_descending_id_ties() {
    let records = [
        ("FOO-0001", "Beta", Some("high"), Some("high")),
        ("FOO-0002", "alpha", Some("highest"), Some("low")),
        ("FOO-0003", "Alpha", None, None),
        ("FOO-0004", "zeta", Some("low"), Some("highest")),
        ("FOO-0005", "beta", Some("high"), Some("medium")),
        ("FOO-0006", "omega", Some("medium"), None),
    ]
    .into_iter()
    .map(|(id, title, priority, effort)| TaskRecord {
        title: title.to_string(),
        priority: priority.map(str::to_string),
        effort: effort.map(str::to_string),
        ..record(id)
    })
    .collect();
    let (store, registry) = foo_store(records);
    for (order, numbers) in [
        ("priority", [2, 5, 1, 6, 3, 4]),
        ("priority:asc", [4, 6, 3, 5, 1, 2]),
        ("effort", [2, 5, 1, 4, 6, 3]),
        ("effort:desc", [4, 1, 5, 2, 6, 3]),
        ("title", [3, 2, 5, 1, 6, 4]),
        ("title:desc", [4, 6, 5, 1, 3, 2]),
    ] {
        let result = run(
            &store,
            &registry,
            &ListTasks {
                order: Some(order.parse().unwrap()),
                ..default_query()
            },
        )
        .await
        .unwrap();
        let expected: Vec<_> = numbers.map(|number| format!("FOO-{number:04}")).into();
        assert_eq!(listed_ids(&result), expected, "{order}");
    }
    let result = run(
        &store,
        &registry,
        &ListTasks {
            priority: Some(PriorityTier::Medium),
            ..default_query()
        },
    )
    .await
    .unwrap();
    assert_eq!(listed_ids(&result), ["FOO-0006", "FOO-0003"]);
    assert!(
        flat(&result)
            .iter()
            .all(|task| task.priority == Some(PriorityTier::Medium))
    );
}

#[tokio::test]
async fn title_sort_preserves_unicode_case_and_descending_id_ties_in_both_directions() {
    let records = [
        ("FOO-0001", "Éclair"),
        ("FOO-0002", "éclair"),
        ("FOO-0003", "Ωmega"),
        ("FOO-0004", "ωmega"),
    ]
    .into_iter()
    .map(|(id, title)| TaskRecord {
        title: title.into(),
        ..record(id)
    })
    .collect();
    let (store, registry) = foo_store(records);
    for (order, expected) in [
        ("title", ["FOO-0002", "FOO-0001", "FOO-0004", "FOO-0003"]),
        (
            "title:desc",
            ["FOO-0004", "FOO-0003", "FOO-0002", "FOO-0001"],
        ),
    ] {
        let result = run(
            &store,
            &registry,
            &ListTasks {
                order: Some(order.parse().unwrap()),
                ..default_query()
            },
        )
        .await
        .unwrap();
        assert_eq!(listed_ids(&result), expected);
    }
}

#[tokio::test]
async fn all_orders_globally_by_priority_before_applying_an_explicit_cap() {
    let (store, registry) = foo_store(vec![
        TaskRecord {
            priority: Some("low".to_string()),
            ..record("FOO-0001")
        },
        TaskRecord {
            priority: Some("highest".to_string()),
            ..record("FOO-0002")
        },
        TaskRecord {
            priority: Some("high".to_string()),
            ..record("FOO-0003")
        },
    ]);
    let mut query = ListTasks {
        all: true,
        order: Some("priority".parse().unwrap()),
        ..default_query()
    };
    assert_eq!(
        listed_ids(&run(&store, &registry, &query).await.unwrap()),
        ["FOO-0002", "FOO-0003", "FOO-0001"]
    );
    query.number = TaskListLimit::try_new(1).ok();
    let capped = run(&store, &registry, &query).await.unwrap();
    assert_eq!(listed_ids(&capped), ["FOO-0002"]);
    assert_eq!(capped.hidden, 2);
}

#[tokio::test]
async fn statuses_expose_store_read_failures_as_unavailable() {
    use crate::support::InMemoryStoreError;
    let task = TaskRecord {
        blocked_by: stored_blocked_by(&["FOO-0001"]),
        ..record("FOO-0002")
    };
    let store = InMemoryStore::default()
        .with_project("foo", vec![task])
        .with_record_read(
            "FOO-0001",
            Err(InMemoryStoreError::Injected {
                operation: "task-read",
            }),
        );
    let result = run(
        &store,
        &[project("FOO", "foo")],
        &ListTasks {
            detail: ListDetail::Detailed,
            ..default_query()
        },
    )
    .await
    .unwrap();
    let listed = flat(&result);
    let statuses = &listed[0].details.as_ref().unwrap().blocked_by_statuses;
    assert!(matches!(statuses.as_slice(), [BlockedByStatus {
        id, resolution: BlockedByResolution::Unavailable { reason }, ..
    }] if id.as_ref() == "FOO-0001" && reason == "injected in-memory store failure: task-read"));
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn detailed_page_reads_only_its_referenced_projects(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    crate::support::insert_unrelated_invalid_project(&pool).await;
    let store = InMemoryStore::default().with_project(
        "foo",
        vec![
            record("FOO-0001"),
            TaskRecord {
                blocked_by: stored_blocked_by(&["BAD-0001"]),
                ..record("FOO-0002")
            },
        ],
    );
    let mut query = ListTasks {
        project_id: Some("FOO".parse().unwrap()),
        detail: ListDetail::Detailed,
        order: Some("id:asc".parse().unwrap()),
        page_size: Some(pwf_wire::task::TaskPageSize::try_new(1).unwrap()),
        ..default_query()
    };
    let snapshots = list_tasks::ListTasksSnapshots::default();
    let first = list_tasks::execute(
        &query,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
        &snapshots,
        &FixedSettings::default(),
        &TaskClaims::default(),
    )
    .await
    .unwrap();
    assert_eq!(listed_ids(&first), ["FOO-0001"]);
    query.page_token = Some(first.next_page_token.unwrap());
    let second = list_tasks::execute(
        &query,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
        &snapshots,
        &FixedSettings::default(),
        &TaskClaims::default(),
    )
    .await;
    assert!(matches!(second, Err(ListTasksError::QueryProject(_))));
}

#[tokio::test]
async fn project_scope_limits_all_project_listings_and_binds_cursors() {
    let (store, registry) = store_and_registry(&[
        in_project("companion-project", record("AUX-0001")),
        in_project("foo", record("FOO-0001")),
        in_project("foo", record("FOO-0002")),
    ]);
    let scope = |ids: &[&str]| {
        pwf_models::project::ProjectIdSet::try_new(ids.iter().map(|id| id.parse().unwrap())).ok()
    };
    let mut query = ListTasks {
        project_scope: scope(&["FOO", "ZZZ"]),
        page_size: TaskPageSize::try_new(1).ok(),
        ..default_query()
    };

    let snapshots = list_tasks::ListTasksSnapshots::default();
    let first = run_with_snapshots(&store, &registry, &query, &snapshots)
        .await
        .unwrap();
    assert_eq!(listed_ids(&first), ["FOO-0002"]);
    query.page_token = first.next_page_token;
    assert_eq!(
        listed_ids(
            &run_with_snapshots(&store, &registry, &query, &snapshots)
                .await
                .unwrap()
        ),
        ["FOO-0001"]
    );

    query.project_scope = scope(&["AUX"]);
    assert!(matches!(
        run_with_snapshots(&store, &registry, &query, &snapshots)
            .await
            .unwrap_err(),
        ListTasksError::InvalidPageToken { .. }
    ));
    query.page_token = None;
    query.page_size = None;
    assert_eq!(
        listed_ids(&run(&store, &registry, &query).await.unwrap()),
        ["AUX-0001"]
    );
}

mod folding {
    use pwf_application::ports::task_groups::{TaskGroupChange, TaskGroupStore};
    use pwf_infra::task_group_store::SqliteTaskGroupStore;
    use pwf_models::task::{FoldChoice, TaskGroupName};

    use super::*;

    fn name(raw: &str) -> TaskGroupName {
        TaskGroupName::try_new(raw).unwrap()
    }

    fn id(raw: &str) -> TaskId {
        TaskId::try_new(raw).unwrap()
    }

    /// FOO-0005 blocks FOO-0004 and FOO-0003; FOO-0002 and FOO-0001 form `release_prep`,
    /// where FOO-0001 waits on a backlogged FOO-0006 that the default listing hides.
    async fn fixture(pool: &sqlx::SqlitePool) -> InMemoryStore {
        insert_project(pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
        SqliteTaskGroupStore::new(pool.clone())
            .apply_task_group_changes(
                &"FOO".parse().unwrap(),
                &[
                    TaskGroupChange::Create {
                        name: name("release_prep"),
                        parent: None,
                    },
                    TaskGroupChange::Assign {
                        task: id("FOO-0002"),
                        group: Some(name("release_prep")),
                    },
                    TaskGroupChange::Assign {
                        task: id("FOO-0001"),
                        group: Some(name("release_prep")),
                    },
                    TaskGroupChange::ChooseFold {
                        task: id("FOO-0003"),
                        choice: Some(FoldChoice::Independent),
                    },
                ],
            )
            .await
            .unwrap();
        InMemoryStore::default().with_project(
            "foo",
            vec![
                TaskRecord {
                    status: TaskStatus::Backlog,
                    ..record("FOO-0006")
                },
                record("FOO-0005"),
                TaskRecord {
                    blocked_by: stored_blocked_by(&["FOO-0005"]),
                    ..record("FOO-0004")
                },
                TaskRecord {
                    blocked_by: stored_blocked_by(&["FOO-0005"]),
                    ..record("FOO-0003")
                },
                record("FOO-0002"),
                TaskRecord {
                    blocked_by: stored_blocked_by(&["FOO-0006"]),
                    ..record("FOO-0001")
                },
            ],
        )
    }

    async fn list(
        pool: &sqlx::SqlitePool,
        store: &InMemoryStore,
        query: ListTasks,
    ) -> Result<ListedTasks, ListTasksError> {
        list_tasks::execute(
            &query,
            store,
            &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
            &SqliteTaskGroupStore::new(pool.clone()),
            &list_tasks::ListTasksSnapshots::default(),
            &FixedSettings::default(),
            &TaskClaims::default(),
        )
        .await
    }

    fn query(folding: TaskListFolding) -> ListTasks {
        ListTasks {
            project_id: Some("FOO".parse().unwrap()),
            folding,
            ..default_query()
        }
    }

    #[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
    async fn content_tree_rows_preserve_marks_and_read_representatives_once(
        pool: sqlx::SqlitePool,
    ) {
        let fixture = fixture(&pool).await;
        let summary = list(&pool, &fixture, query(TaskListFolding::Tree))
            .await
            .unwrap();
        for detail in [ListDetail::Preview, ListDetail::Detailed] {
            let store = InMemoryStore::default().with_project("foo", fixture.tasks("foo"));
            let mut result = list(
                &pool,
                &store,
                ListTasks {
                    detail,
                    ..query(TaskListFolding::Tree)
                },
            )
            .await
            .unwrap();
            for row in &mut result.rows {
                row.for_each_task_mut(&mut |task| {
                    let details = task.details.take().unwrap();
                    assert_eq!(details.source.is_some(), detail == ListDetail::Detailed);
                });
            }
            assert_eq!(result.rows, summary.rows);
            for task_id in [id("FOO-0002"), id("FOO-0001")] {
                assert_eq!(
                    store
                        .record_reads()
                        .iter()
                        .filter(|read| **read == task_id)
                        .count(),
                    1
                );
            }
        }
    }

    #[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
    async fn content_rows_drop_whole_rows_after_nested_changes(pool: sqlx::SqlitePool) {
        let fixture = fixture(&pool).await;
        for detail in [ListDetail::Preview, ListDetail::Detailed] {
            for (folding, changed_id, cap, expected, hidden) in [
                (TaskListFolding::Tree, "FOO-0004", 2, &["FOO-0003"][..], 1),
                (
                    TaskListFolding::Folded,
                    "FOO-0002",
                    3,
                    &["FOO-0005", "FOO-0003"][..],
                    0,
                ),
                (
                    TaskListFolding::Tree,
                    "FOO-0001",
                    3,
                    &["FOO-0005", "FOO-0003"][..],
                    0,
                ),
            ] {
                for missing in [false, true] {
                    let tasks = fixture.tasks("foo");
                    let mut fresh = tasks
                        .iter()
                        .find(|task| task.id == id(changed_id))
                        .unwrap()
                        .clone();
                    fresh.status = TaskStatus::Done;
                    let store = InMemoryStore::default()
                        .with_project("foo", tasks)
                        .with_record_read(changed_id, Ok((!missing).then_some(fresh)));
                    let result = list(
                        &pool,
                        &store,
                        ListTasks {
                            detail,
                            number: TaskListLimit::try_new(cap).ok(),
                            ..query(folding)
                        },
                    )
                    .await
                    .unwrap();
                    assert_eq!(
                        listed_ids(&result),
                        expected,
                        "{detail:?}, {folding:?}, {changed_id}, {missing}"
                    );
                    assert_eq!(result.hidden, hidden);
                    assert!(flat(&result).iter().all(|task| task.details.is_some()));
                }
            }
        }
    }

    #[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
    async fn folded_lists_count_rows_and_carry_blocked_and_group_marks(pool: sqlx::SqlitePool) {
        let store = fixture(&pool).await;
        let folded = list(&pool, &store, query(TaskListFolding::Folded))
            .await
            .unwrap();
        assert!(
            matches!(
                folded.rows.as_slice(),
                [
                    TaskListRow::Task(_),
                    TaskListRow::Task(_),
                    TaskListRow::Group(_)
                ]
            ),
            "{:?}",
            folded.rows
        );
        let [
            TaskListRow::Task(blocker),
            TaskListRow::Task(independent),
            TaskListRow::Group(group),
        ] = folded.rows.as_slice()
        else {
            return;
        };
        assert_eq!(blocker.task.id, id("FOO-0005"));
        assert_eq!(blocker.dependent_count, 1);
        assert_eq!(blocker.dependents, []);
        assert_eq!(independent.task.id, id("FOO-0003"));
        assert!(independent.task.blocked);
        assert_eq!(independent.task.fold_choice, Some(FoldChoice::Independent));
        assert_eq!(group.path.to_string(), "release_prep");
        assert_eq!(group.member_count, 2);
        assert_eq!(group.representative.id, id("FOO-0002"));
        assert_eq!(
            group.representative.group.as_ref().map(ToString::to_string),
            Some("release_prep".to_string())
        );

        let capped = list(
            &pool,
            &store,
            ListTasks {
                number: TaskListLimit::try_new(2).ok(),
                ..query(TaskListFolding::Folded)
            },
        )
        .await
        .unwrap();
        assert_eq!(capped.rows.len(), 2);
        assert_eq!(capped.hidden, 1);
    }

    #[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
    async fn flat_and_tree_lists_keep_every_task(pool: sqlx::SqlitePool) {
        let store = fixture(&pool).await;
        let flat_list = list(&pool, &store, query(TaskListFolding::Flat))
            .await
            .unwrap();
        assert_eq!(
            listed_ids(&flat_list),
            ["FOO-0005", "FOO-0004", "FOO-0003", "FOO-0002", "FOO-0001"]
        );
        let blocked: Vec<bool> = flat(&flat_list).iter().map(|task| task.blocked).collect();
        assert_eq!(blocked, [false, true, true, false, true]);

        let tree = list(&pool, &store, query(TaskListFolding::Tree))
            .await
            .unwrap();
        assert!(
            matches!(
                tree.rows.as_slice(),
                [TaskListRow::Task(_), _, TaskListRow::Group(_)]
            ),
            "{:?}",
            tree.rows
        );
        let [TaskListRow::Task(blocker), _, TaskListRow::Group(group)] = tree.rows.as_slice()
        else {
            return;
        };
        assert_eq!(blocker.dependents[0].task.id, id("FOO-0004"));
        assert_eq!(group.members.len(), 2);
    }

    #[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
    async fn group_filters_list_one_expanded_subtree(pool: sqlx::SqlitePool) {
        let store = fixture(&pool).await;
        let filtered = list(
            &pool,
            &store,
            ListTasks {
                group: Some("release_prep".parse().unwrap()),
                ..query(TaskListFolding::Folded)
            },
        )
        .await
        .unwrap();
        assert_eq!(listed_ids(&filtered), ["FOO-0002", "FOO-0001"]);
        assert!(matches!(
            list(
                &pool,
                &store,
                ListTasks {
                    group: Some("missing".parse().unwrap()),
                    ..query(TaskListFolding::Folded)
                },
            )
            .await,
            Err(ListTasksError::Group(_))
        ));
        assert!(matches!(
            list(
                &pool,
                &store,
                ListTasks {
                    project_id: None,
                    group: Some("release_prep".parse().unwrap()),
                    ..query(TaskListFolding::Folded)
                },
            )
            .await,
            Err(ListTasksError::GroupWithoutProject)
        ));
    }

    #[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
    async fn folded_pages_resume_after_their_last_row(pool: sqlx::SqlitePool) {
        let store = fixture(&pool).await;
        let snapshots = list_tasks::ListTasksSnapshots::default();
        let mut paged = ListTasks {
            page_size: Some(TaskPageSize::try_new(2).unwrap()),
            ..query(TaskListFolding::Folded)
        };
        let run_page = |query: ListTasks| {
            let snapshots = &snapshots;
            let pool = pool.clone();
            let store = &store;
            async move {
                list_tasks::execute(
                    &query,
                    store,
                    &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
                    &SqliteTaskGroupStore::new(pool),
                    snapshots,
                    &FixedSettings::default(),
                    &TaskClaims::default(),
                )
                .await
                .unwrap()
            }
        };
        let first = run_page(paged.clone()).await;
        assert_eq!(listed_ids(&first), ["FOO-0005", "FOO-0003"]);
        paged.page_token = first.next_page_token;
        let second = run_page(paged.clone()).await;
        assert_eq!(listed_ids(&second), ["FOO-0002"]);
        assert_eq!(second.next_page_token, None);
        paged.folding = TaskListFolding::Tree;
        assert!(matches!(
            list(&pool, &store, paged).await,
            Err(ListTasksError::InvalidPageToken { .. })
        ));
    }
}
