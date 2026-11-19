use std::collections::BTreeSet;

use pwf_application::ports::{
    project_store::ProjectStore,
    task_groups::{
        ProjectGroupingRecords, TaskGroupChange, TaskGroupRecord, TaskGroupStore,
        TaskGroupingRecords,
    },
};
use pwf_models::{
    project::{
        HomeDirectory, ProjectId, ProjectName, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
    },
    task::{FoldChoice, TaskGroupName, TaskId},
};
use pwf_wire::project::{GetProject, ProjectFields, ProjectStatusFilter, RenameProject};

use super::SqliteTaskGroupStore;
use crate::project_store::SqliteProjectStore;

fn home() -> HomeDirectory {
    HomeDirectory::new(std::env::temp_dir().join("pwf-task-group-store-home"))
}

fn project_id(raw: &str) -> ProjectId {
    raw.parse().unwrap()
}

fn fields(raw: &str) -> ProjectFields {
    ProjectFields {
        id: project_id(raw),
        title: ProjectName::try_new(raw).unwrap(),
        source: None,
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(format!("~/tasks/{raw}")).unwrap(),
        ),
        obsidian_vault: None,
        snapshot_enabled: false,
    }
}

fn name(raw: &str) -> TaskGroupName {
    TaskGroupName::try_new(raw).unwrap()
}

fn task(raw: &str) -> TaskId {
    TaskId::try_new(raw).unwrap()
}

fn create(raw: &str, parent: Option<&str>) -> TaskGroupChange {
    TaskGroupChange::Create {
        name: name(raw),
        parent: parent.map(name),
    }
}

fn group(raw: &str, parent: Option<&str>) -> TaskGroupRecord {
    TaskGroupRecord {
        name: name(raw),
        parent: parent.map(name),
    }
}

async fn grouping(store: &SqliteTaskGroupStore, raw: &str) -> ProjectGroupingRecords {
    store
        .read_task_grouping(&BTreeSet::from([project_id(raw)]))
        .await
        .unwrap()
        .remove(&project_id(raw))
        .unwrap()
}

async fn projects(pool: &sqlx::SqlitePool, ids: &[&str]) -> SqliteProjectStore {
    let projects = SqliteProjectStore::new(pool.clone());
    for id in ids {
        projects.add_project(fields(id), &home()).await.unwrap();
    }
    projects
}

#[sqlx::test(migrator = "crate::database::FIXTURE_MIGRATOR")]
async fn changes_create_nested_groups_and_assign_tasks(pool: sqlx::SqlitePool) {
    projects(&pool, &["FOO", "BAR"]).await;
    let store = SqliteTaskGroupStore::new(pool);
    store
        .apply_task_group_changes(
            &project_id("FOO"),
            &[
                create("release_prep", None),
                create("docs", Some("release_prep")),
                TaskGroupChange::Assign {
                    task: task("FOO-0001"),
                    group: Some(name("docs")),
                },
                TaskGroupChange::Assign {
                    task: task("FOO-0002"),
                    group: Some(name("release_prep")),
                },
                TaskGroupChange::ChooseFold {
                    task: task("FOO-0003"),
                    choice: Some(FoldChoice::Independent),
                },
            ],
        )
        .await
        .unwrap();

    let read = store
        .read_task_grouping(&BTreeSet::from([project_id("FOO"), project_id("BAR")]))
        .await
        .unwrap();
    assert_eq!(read[&project_id("BAR")], ProjectGroupingRecords::default());
    assert_eq!(
        read[&project_id("FOO")],
        ProjectGroupingRecords {
            groups: vec![
                group("docs", Some("release_prep")),
                group("release_prep", None)
            ],
            members: vec![
                (task("FOO-0001"), name("docs")),
                (task("FOO-0002"), name("release_prep")),
            ],
            fold_choices: vec![(task("FOO-0003"), FoldChoice::Independent)],
        }
    );

    store
        .apply_task_group_changes(
            &project_id("FOO"),
            &[
                TaskGroupChange::Assign {
                    task: task("FOO-0001"),
                    group: None,
                },
                TaskGroupChange::Assign {
                    task: task("FOO-0002"),
                    group: Some(name("docs")),
                },
                TaskGroupChange::ChooseFold {
                    task: task("FOO-0003"),
                    choice: Some(FoldChoice::Followup),
                },
            ],
        )
        .await
        .unwrap();
    let read = grouping(&store, "FOO").await;
    assert_eq!(read.members, [(task("FOO-0002"), name("docs"))]);
    assert_eq!(
        read.fold_choices,
        [(task("FOO-0003"), FoldChoice::Followup)]
    );
}

#[sqlx::test(migrator = "crate::database::FIXTURE_MIGRATOR")]
async fn point_reads_keep_all_groups_and_isolate_task_values(pool: sqlx::SqlitePool) {
    projects(&pool, &["FOO", "BAR"]).await;
    let store = SqliteTaskGroupStore::new(pool);
    for (project, choice) in [
        ("FOO", FoldChoice::Followup),
        ("BAR", FoldChoice::Independent),
    ] {
        store
            .apply_task_group_changes(
                &project_id(project),
                &[
                    create("release", None),
                    create("docs", Some("release")),
                    create("unrelated", None),
                    TaskGroupChange::Assign {
                        task: task(&format!("{project}-0001")),
                        group: Some(name("docs")),
                    },
                    TaskGroupChange::ChooseFold {
                        task: task(&format!("{project}-0001")),
                        choice: Some(choice),
                    },
                ],
            )
            .await
            .unwrap();
    }
    store
        .apply_task_group_changes(&project_id("BAR"), &[create("bar_only", None)])
        .await
        .unwrap();
    let groups = vec![
        group("docs", Some("release")),
        group("release", None),
        group("unrelated", None),
    ];
    let foo = store
        .read_task_grouping_for_task(&task("FOO-0001"))
        .await
        .unwrap();
    assert_eq!(
        foo,
        TaskGroupingRecords {
            groups: groups.clone(),
            group: Some(name("docs")),
            fold_choice: Some(FoldChoice::Followup),
        }
    );
    let bar = store
        .read_task_grouping_for_task(&task("BAR-0001"))
        .await
        .unwrap();
    assert_eq!(bar.groups.len(), 4);
    assert_eq!(bar.group, Some(name("docs")));
    assert_eq!(bar.fold_choice, Some(FoldChoice::Independent));
    assert_eq!(
        store
            .read_task_grouping_for_task(&task("FOO-0009"))
            .await
            .unwrap(),
        TaskGroupingRecords {
            groups,
            group: None,
            fold_choice: None,
        }
    );
}

#[sqlx::test(migrator = "crate::database::FIXTURE_MIGRATOR")]
async fn point_reads_observe_reassignment_and_ungrouped_fold_choices(pool: sqlx::SqlitePool) {
    projects(&pool, &["FOO"]).await;
    let store = SqliteTaskGroupStore::new(pool);
    store
        .apply_task_group_changes(
            &project_id("FOO"),
            &[
                create("first", None),
                create("second", None),
                TaskGroupChange::Assign {
                    task: task("FOO-0001"),
                    group: Some(name("first")),
                },
            ],
        )
        .await
        .unwrap();
    for assigned in [Some("first"), Some("second"), None] {
        store
            .apply_task_group_changes(
                &project_id("FOO"),
                &[
                    TaskGroupChange::Assign {
                        task: task("FOO-0001"),
                        group: assigned.map(name),
                    },
                    TaskGroupChange::ChooseFold {
                        task: task("FOO-0001"),
                        choice: Some(FoldChoice::Independent),
                    },
                ],
            )
            .await
            .unwrap();
        let read = store
            .read_task_grouping_for_task(&task("FOO-0001"))
            .await
            .unwrap();
        assert_eq!(read.group, assigned.map(name));
        assert_eq!(read.fold_choice, Some(FoldChoice::Independent));
    }
    store
        .apply_task_group_changes(
            &project_id("FOO"),
            &[TaskGroupChange::ChooseFold {
                task: task("FOO-0001"),
                choice: None,
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .read_task_grouping_for_task(&task("FOO-0001"))
            .await
            .unwrap()
            .fold_choice,
        None
    );
}

#[sqlx::test(migrator = "crate::database::FIXTURE_MIGRATOR")]
async fn removing_a_group_ungroups_members_and_lifts_subgroups(pool: sqlx::SqlitePool) {
    projects(&pool, &["FOO"]).await;
    let store = SqliteTaskGroupStore::new(pool);
    store
        .apply_task_group_changes(
            &project_id("FOO"),
            &[
                create("release_prep", None),
                create("docs", Some("release_prep")),
                create("api", Some("docs")),
                create("guides", Some("docs")),
                TaskGroupChange::Assign {
                    task: task("FOO-0001"),
                    group: Some(name("docs")),
                },
                TaskGroupChange::Assign {
                    task: task("FOO-0002"),
                    group: Some(name("api")),
                },
            ],
        )
        .await
        .unwrap();

    store
        .apply_task_group_changes(
            &project_id("FOO"),
            &[TaskGroupChange::Remove { name: name("docs") }],
        )
        .await
        .unwrap();

    let read = grouping(&store, "FOO").await;
    assert_eq!(
        read.groups,
        [
            group("api", Some("release_prep")),
            group("guides", Some("release_prep")),
            group("release_prep", None),
        ]
    );
    assert_eq!(read.members, [(task("FOO-0002"), name("api"))]);
}

#[sqlx::test(migrator = "crate::database::FIXTURE_MIGRATOR")]
async fn failed_change_sets_leave_groups_unchanged(pool: sqlx::SqlitePool) {
    projects(&pool, &["FOO"]).await;
    let store = SqliteTaskGroupStore::new(pool);
    for changes in [
        vec![create("docs", None), create("api", Some("missing"))],
        vec![
            create("docs", None),
            TaskGroupChange::Assign {
                task: task("BAR-0001"),
                group: Some(name("docs")),
            },
        ],
        vec![create("docs", None), create("docs", None)],
    ] {
        assert!(
            store
                .apply_task_group_changes(&project_id("FOO"), &changes)
                .await
                .is_err()
        );
        assert_eq!(
            grouping(&store, "FOO").await,
            ProjectGroupingRecords::default()
        );
    }
}

#[sqlx::test(migrator = "crate::database::FIXTURE_MIGRATOR")]
async fn grouping_follows_project_renames_and_their_compensation(pool: sqlx::SqlitePool) {
    let projects = projects(&pool, &["FOO"]).await;
    let store = SqliteTaskGroupStore::new(pool);
    store
        .apply_task_group_changes(
            &project_id("FOO"),
            &[
                create("release_prep", None),
                create("docs", Some("release_prep")),
                TaskGroupChange::Assign {
                    task: task("FOO-0007"),
                    group: Some(name("docs")),
                },
                TaskGroupChange::ChooseFold {
                    task: task("FOO-0007"),
                    choice: Some(FoldChoice::Followup),
                },
            ],
        )
        .await
        .unwrap();
    let current = projects
        .get_project(GetProject::new(
            project_id("FOO"),
            ProjectStatusFilter::IncludingPaused,
        ))
        .await
        .unwrap();

    let renamed = projects
        .rename_project(
            RenameProject {
                current_id: project_id("FOO"),
                fields: fields("BAR"),
            },
            &current,
            &home(),
        )
        .await
        .unwrap();
    assert_eq!(
        grouping(&store, "FOO").await,
        ProjectGroupingRecords::default()
    );
    let moved = grouping(&store, "BAR").await;
    assert_eq!(moved.members, [(task("BAR-0007"), name("docs"))]);
    assert_eq!(
        moved.fold_choices,
        [(task("BAR-0007"), FoldChoice::Followup)]
    );

    projects
        .rename_project(
            RenameProject {
                current_id: project_id("BAR"),
                fields: fields("FOO"),
            },
            &renamed,
            &home(),
        )
        .await
        .unwrap();
    let restored = grouping(&store, "FOO").await;
    assert_eq!(
        restored.groups,
        [
            group("docs", Some("release_prep")),
            group("release_prep", None)
        ]
    );
    assert_eq!(restored.members, [(task("FOO-0007"), name("docs"))]);
}
