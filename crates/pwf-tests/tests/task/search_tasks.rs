use std::collections::BTreeSet;

use pwf_application::{
    ports::{
        task_groups::{TaskGroupChange, TaskGroupStore},
        task_search::TaskSearchRanker,
        user_settings::{UserSettingsLoadError, UserSettingsReader},
    },
    task::search_tasks::{self, TaskSearchCache},
};
use pwf_infra::{obsidian::ObsidianStore, task_group_store::SqliteTaskGroupStore};
use pwf_models::{
    project::HomeDirectory,
    settings::{TaskSearchBackend, UserSettings},
};
use pwf_wire::task::{ListDetail, SearchTasks, StatusFilter, TaskSearchField, TaskSearchScope};

use crate::support::insert_project;

#[derive(Clone)]
struct SemanticSettings;

impl UserSettingsReader for SemanticSettings {
    fn load(&self) -> Result<UserSettings, UserSettingsLoadError> {
        Ok(
            UserSettings::default().with_search_backend(Some(TaskSearchBackend::Claude {
                model: "synthetic-model".parse().unwrap(),
            })),
        )
    }
}

struct MovingRanker {
    groups: SqliteTaskGroupStore,
}

impl TaskSearchRanker for MovingRanker {
    type Error = std::io::Error;

    async fn rank(
        &self,
        _backend: &TaskSearchBackend,
        _query: &str,
        candidates: &[(&str, &str)],
        _limit: usize,
    ) -> Result<Vec<String>, Self::Error> {
        let offered: BTreeSet<_> = candidates.iter().map(|(id, _)| *id).collect();
        assert_eq!(offered, BTreeSet::from(["FOO-0001", "FOO-0002"]));
        self.groups
            .apply_task_group_changes(
                &"FOO".parse().unwrap(),
                &[TaskGroupChange::Assign {
                    task: "FOO-0001".parse().unwrap(),
                    group: Some("other".parse().unwrap()),
                }],
            )
            .await
            .map_err(std::io::Error::other)?;
        Ok(vec!["FOO-0001".into(), "FOO-0002".into()])
    }
}

struct AnswerRanker(Option<Vec<String>>);

impl TaskSearchRanker for AnswerRanker {
    type Error = std::io::Error;

    fn rank(
        &self,
        _backend: &TaskSearchBackend,
        _query: &str,
        _candidates: &[(&str, &str)],
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Vec<String>, Self::Error>> + Send {
        std::future::ready(
            self.0
                .clone()
                .map(|ids| ids.into_iter().take(limit).collect())
                .ok_or_else(|| std::io::Error::other("provider unavailable")),
        )
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn semantic_queries_rank_heading_matches_before_provider_only_picks_and_prefer_active(
    pool: sqlx::SqlitePool,
) {
    let directory = tempfile::tempdir().unwrap();
    insert_project(
        &pool,
        "FOO",
        "foo",
        "/projects/foo",
        directory.path().to_str().unwrap(),
        false,
    )
    .await;
    for (number, status, title) in [
        (1, "active", "Billing: prepare revised invoice delivery"),
        (2, "done", "Invoice dashboard"),
        (3, "active", "Billing document retries"),
        (4, "backlog", "Invoice reconciliation"),
        (5, "cancelled", "Invoice migration"),
        (6, "done", "Invoice export"),
    ] {
        std::fs::write(
            directory.path().join(format!("FOO-{number:04}.md")),
            format!("---\nid: FOO-{number:04}\nstatus: {status}\ntitle: {title:?}\n---\n"),
        )
        .unwrap();
    }
    let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
    let projects = crate::support::project_store(&pool);
    let groups = SqliteTaskGroupStore::new(pool);
    let cache = TaskSearchCache::default();
    let model_ids = vec![
        "FOO-0006".to_owned(),
        "FOO-0002".to_owned(),
        "FOO-0003".to_owned(),
    ];
    let local_expected = vec!["FOO-0001", "FOO-0004", "FOO-0006", "FOO-0005", "FOO-0002"];
    // FOO-0003 is the provider's only pick without "invoice" in its title, so every heading
    // match, even a closed one, ranks before it.
    for (answer, limit, expected, hidden) in [
        (Some(model_ids.clone()), 1, vec!["FOO-0001"], 5),
        (
            Some(model_ids.clone()),
            5,
            vec!["FOO-0001", "FOO-0004", "FOO-0006", "FOO-0002", "FOO-0005"],
            1,
        ),
        (
            Some(model_ids),
            6,
            vec![
                "FOO-0001", "FOO-0004", "FOO-0006", "FOO-0002", "FOO-0005", "FOO-0003",
            ],
            0,
        ),
        (Some(Vec::new()), 6, local_expected.clone(), 0),
        (None, 6, local_expected, 0),
    ] {
        let result = search_tasks::execute(
            SearchTasks {
                text: pwf_wire::task::TaskSearchText::try_new("invoice".into()).unwrap(),
                field: TaskSearchField::All,
                scope: TaskSearchScope::Project {
                    id: "FOO".parse().unwrap(),
                    group: None,
                },
                status: StatusFilter::All,
                limit: Some(pwf_models::settings::TaskQueryLimit::try_new(limit).unwrap()),
                detail: ListDetail::Summary,
                task_ids: None,
            },
            &store,
            &projects,
            &groups,
            &SemanticSettings,
            &AnswerRanker(answer),
            &cache,
        )
        .await
        .unwrap();
        let found: Vec<_> = result
            .found
            .iter()
            .map(|found| found.task.id.as_ref())
            .collect();
        assert_eq!(found, expected);
        assert_eq!(result.hidden, hidden);
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn semantic_no_match_is_empty_while_provider_errors_keep_local_matches(
    pool: sqlx::SqlitePool,
) {
    let directory = tempfile::tempdir().unwrap();
    insert_project(
        &pool,
        "FOO",
        "foo",
        "/projects/foo",
        directory.path().to_str().unwrap(),
        false,
    )
    .await;
    std::fs::write(
        directory.path().join("FOO-0001.md"),
        "---\nid: FOO-0001\nstatus: active\ntitle: Billing report\n---\nNeedle in a billing report.\n",
    )
    .unwrap();
    let store = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
    let projects = crate::support::project_store(&pool);
    let groups = SqliteTaskGroupStore::new(pool);
    let cache = TaskSearchCache::default();
    for (query, answer, expected) in [
        ("needle", Some(Vec::new()), Vec::<&str>::new()),
        ("needle", None, vec!["FOO-0001"]),
        ("FOO-0001", Some(Vec::new()), vec!["FOO-0001"]),
        ("foo-0001", Some(Vec::new()), vec!["FOO-0001"]),
    ] {
        let result = search_tasks::execute(
            SearchTasks {
                text: pwf_wire::task::TaskSearchText::try_new(query.into()).unwrap(),
                field: TaskSearchField::All,
                scope: TaskSearchScope::Project {
                    id: "FOO".parse().unwrap(),
                    group: None,
                },
                status: StatusFilter::All,
                limit: None,
                detail: ListDetail::Summary,
                task_ids: None,
            },
            &store,
            &projects,
            &groups,
            &SemanticSettings,
            &AnswerRanker(answer),
            &cache,
        )
        .await
        .unwrap();
        let found: Vec<_> = result
            .found
            .iter()
            .map(|found| found.task.id.as_ref())
            .collect();
        assert_eq!(found, expected);
        assert_eq!(result.hidden, 0);
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn semantic_candidates_and_projected_paths_share_the_group_selection(pool: sqlx::SqlitePool) {
    let directory = tempfile::tempdir().unwrap();
    insert_project(
        &pool,
        "FOO",
        "foo",
        "/projects/foo",
        directory.path().to_str().unwrap(),
        false,
    )
    .await;
    for (number, title) in [(1, "Related design"), (2, "Needle"), (3, "Needle outside")] {
        std::fs::write(
            directory.path().join(format!("FOO-{number:04}.md")),
            format!("---\nid: FOO-{number:04}\nstatus: active\ntitle: {title}\n---\nSaved body\n"),
        )
        .unwrap();
    }
    let groups = SqliteTaskGroupStore::new(pool.clone());
    groups
        .apply_task_group_changes(
            &"FOO".parse().unwrap(),
            &[
                TaskGroupChange::Create {
                    name: "release_prep".parse().unwrap(),
                    parent: None,
                },
                TaskGroupChange::Create {
                    name: "docs".parse().unwrap(),
                    parent: Some("release_prep".parse().unwrap()),
                },
                TaskGroupChange::Create {
                    name: "other".parse().unwrap(),
                    parent: None,
                },
                TaskGroupChange::Assign {
                    task: "FOO-0001".parse().unwrap(),
                    group: Some("release_prep".parse().unwrap()),
                },
                TaskGroupChange::Assign {
                    task: "FOO-0002".parse().unwrap(),
                    group: Some("docs".parse().unwrap()),
                },
                TaskGroupChange::Assign {
                    task: "FOO-0003".parse().unwrap(),
                    group: Some("other".parse().unwrap()),
                },
            ],
        )
        .await
        .unwrap();
    let result = search_tasks::execute(
        SearchTasks {
            text: pwf_wire::task::TaskSearchText::try_new("needle".into()).unwrap(),
            field: TaskSearchField::All,
            scope: TaskSearchScope::Project {
                id: "FOO".parse().unwrap(),
                group: Some("release_prep".parse().unwrap()),
            },
            status: StatusFilter::All,
            limit: Some(pwf_models::settings::TaskQueryLimit::try_new(2).unwrap()),
            detail: ListDetail::Summary,
            task_ids: None,
        },
        &ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf())),
        &crate::support::project_store(&pool),
        &groups,
        &SemanticSettings,
        &MovingRanker {
            groups: groups.clone(),
        },
        &TaskSearchCache::default(),
    )
    .await
    .unwrap();
    let found: Vec<_> = result
        .found
        .iter()
        .map(|found| {
            (
                found.task.id.to_string(),
                found.task.group.as_ref().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("FOO-0002".to_string(), "release_prep/docs".to_string()),
            ("FOO-0001".to_string(), "release_prep".to_string()),
        ]
    );
    assert_eq!(result.hidden, 0);
}
