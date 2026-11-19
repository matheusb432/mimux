use std::sync::Mutex;

use pwf_application::{
    ports::{
        task_grouping_advisor::{
            GroupingAdviceError, GroupingQuestion, GroupingSuggestions, SuggestedFold,
            SuggestedGroup, TaskGroupingAdvisor,
        },
        task_groups::{TaskGroupChange, TaskGroupStore},
        user_settings::{UserSettingsLoadError, UserSettingsReader},
    },
    task::group::{
        apply_task_grouping::{self, ApplyTaskGroupingError},
        delete_task_group, list_task_groups, propose_task_grouping,
    },
};
use pwf_infra::{project_store::SqliteProjectStore, task_group_store::SqliteTaskGroupStore};
use pwf_models::{
    session::AgentModel,
    settings::UserSettings,
    task::{FoldChoice, TaskGroupName, TaskId, TaskStatus},
};
use pwf_wire::task::{
    TaskRecord,
    group::{AcceptedFold, AcceptedGroup, ApplyTaskGrouping, DeleteTaskGroup},
};

use crate::support::{InMemoryStore, insert_project, stored_blocked_by, task_record};

fn name(raw: &str) -> TaskGroupName {
    TaskGroupName::try_new(raw).unwrap()
}

fn id(raw: &str) -> TaskId {
    TaskId::try_new(raw).unwrap()
}

#[derive(Clone, Default)]
struct DefaultSettings;

impl UserSettingsReader for DefaultSettings {
    fn load(&self) -> Result<UserSettings, UserSettingsLoadError> {
        Ok(UserSettings::default())
    }
}

/// Records the question and answers with fixed suggestions.
#[derive(Default)]
struct FixedAdvisor {
    asked: Mutex<Option<(AgentModel, GroupingQuestion)>>,
    answer: GroupingSuggestions,
}

impl TaskGroupingAdvisor for FixedAdvisor {
    fn suggest(
        &self,
        model: &AgentModel,
        question: &GroupingQuestion,
    ) -> impl Future<Output = Result<GroupingSuggestions, GroupingAdviceError>> + Send {
        *self.asked.lock().unwrap() = Some((model.clone(), question.clone()));
        std::future::ready(Ok(self.answer.clone()))
    }
}

/// FOO-0004 waits on active FOO-0003; FOO-0002 is in `release_prep`; FOO-0001 is done.
async fn fixture(pool: &sqlx::SqlitePool) -> (InMemoryStore, SqliteTaskGroupStore) {
    insert_project(pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let groups = SqliteTaskGroupStore::new(pool.clone());
    groups
        .apply_task_group_changes(
            &"FOO".parse().unwrap(),
            &[
                TaskGroupChange::Create {
                    name: name("release_prep"),
                    parent: None,
                },
                TaskGroupChange::Create {
                    name: name("docs"),
                    parent: Some(name("release_prep")),
                },
                TaskGroupChange::Assign {
                    task: id("FOO-0002"),
                    group: Some(name("release_prep")),
                },
                TaskGroupChange::Assign {
                    task: id("FOO-0001"),
                    group: Some(name("release_prep")),
                },
            ],
        )
        .await
        .unwrap();
    let store = InMemoryStore::default().with_project(
        "foo",
        vec![
            TaskRecord {
                blocked_by: stored_blocked_by(&["FOO-0003"]),
                ..task_record("FOO-0004")
            },
            task_record("FOO-0003"),
            task_record("FOO-0002"),
            TaskRecord {
                status: TaskStatus::Done,
                ..task_record("FOO-0001")
            },
        ],
    );
    (store, groups)
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn group_lists_follow_tree_order_and_count_open_members(pool: sqlx::SqlitePool) {
    let (store, groups) = fixture(&pool).await;
    let listed = list_task_groups::execute(
        "FOO".parse().unwrap(),
        &store,
        &SqliteProjectStore::new(pool.clone()),
        &groups,
    )
    .await
    .unwrap();
    let rows: Vec<(String, usize)> = listed
        .into_iter()
        .map(|group| (group.path.to_string(), group.open_member_count))
        .collect();
    assert_eq!(
        rows,
        [
            ("release_prep".to_string(), 1),
            ("release_prep/docs".to_string(), 0),
        ]
    );

    delete_task_group::execute(
        DeleteTaskGroup {
            project_id: "FOO".parse().unwrap(),
            name: name("release_prep"),
        },
        &SqliteProjectStore::new(pool.clone()),
        &groups,
    )
    .await
    .unwrap();
    let listed = list_task_groups::execute(
        "FOO".parse().unwrap(),
        &store,
        &SqliteProjectStore::new(pool.clone()),
        &groups,
    )
    .await
    .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path.to_string(), "docs");
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn proposals_ask_about_open_ungrouped_tasks_and_validate_the_answer(pool: sqlx::SqlitePool) {
    let (store, groups) = fixture(&pool).await;
    let advisor = FixedAdvisor {
        answer: GroupingSuggestions {
            folds: vec![SuggestedFold {
                task: "FOO-0004".into(),
                choice: "followup".into(),
                reason: "next step".into(),
            }],
            groups: vec![SuggestedGroup {
                name: "docs".into(),
                parent: None,
                members: vec!["FOO-0003".into(), "FOO-0002".into(), "FOO-0001".into()],
                reason: "documentation".into(),
            }],
        },
        ..FixedAdvisor::default()
    };

    let proposals = propose_task_grouping::execute(
        "FOO".parse().unwrap(),
        &store,
        &SqliteProjectStore::new(pool.clone()),
        &groups,
        &DefaultSettings,
        &advisor,
    )
    .await
    .unwrap();

    let (model, question) = advisor.asked.lock().unwrap().take().unwrap();
    assert_eq!(model.as_ref(), UserSettings::GROUPING_MODEL_DEFAULT);
    let candidates: Vec<(String, bool)> = question
        .candidates
        .iter()
        .map(|candidate| (candidate.id.to_string(), candidate.needs_fold_choice))
        .collect();
    assert_eq!(
        candidates,
        [
            ("FOO-0004".to_string(), true),
            ("FOO-0003".to_string(), false)
        ]
    );
    assert_eq!(
        question.candidates[0].blocked_by,
        [(id("FOO-0003"), Some(TaskStatus::Active))]
    );
    assert_eq!(proposals.folds.len(), 1);
    assert_eq!(proposals.groups[0].members, [id("FOO-0003")]);
    assert!(proposals.groups[0].existing);
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn applying_proposals_writes_them_once_and_rejects_stale_repeats(pool: sqlx::SqlitePool) {
    let (store, groups) = fixture(&pool).await;
    let command = ApplyTaskGrouping {
        project_id: "FOO".parse().unwrap(),
        folds: vec![AcceptedFold {
            task_id: id("FOO-0004"),
            choice: FoldChoice::Followup,
        }],
        groups: vec![AcceptedGroup {
            name: name("api"),
            parent: Some(name("docs")),
            members: vec![id("FOO-0003")],
        }],
    };
    apply_task_grouping::execute(
        command.clone(),
        &store,
        &SqliteProjectStore::new(pool.clone()),
        &groups,
    )
    .await
    .unwrap();
    let listed = list_task_groups::execute(
        "FOO".parse().unwrap(),
        &store,
        &SqliteProjectStore::new(pool.clone()),
        &groups,
    )
    .await
    .unwrap();
    assert_eq!(listed[2].path.to_string(), "release_prep/docs/api");
    assert_eq!(listed[2].open_member_count, 1);

    let error = apply_task_grouping::execute(
        command,
        &store,
        &SqliteProjectStore::new(pool.clone()),
        &groups,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, ApplyTaskGroupingError::Stale { .. }),
        "{error:?}"
    );
}
