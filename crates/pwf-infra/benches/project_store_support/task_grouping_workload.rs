use std::{fs, hint::black_box};

use criterion::{BenchmarkId, Criterion};
use pwf_application::{
    ports::task_groups::{TaskGroupChange, TaskGroupStore as _},
    task::{get_task_inspection, get_task_record},
};
use pwf_infra::{obsidian::ObsidianStore, task_group_store::SqliteTaskGroupStore};
use pwf_models::task::{FoldChoice, TaskId};
use pwf_wire::task::{GetTaskInspection, GroupedTaskRecord, TaskInspection, TaskInspectionOutcome};

use super::{Fixture, require};

const TASK_SOURCE: &str = "---\nid: FOO-0003\ntitle: Inspect benchmark task\nstatus: active\n---\n\nA small authored body.\n";

#[derive(Clone, Copy)]
struct Shape {
    name: &'static str,
    groups: usize,
    members: u16,
}

const SHAPES: [Shape; 4] = [
    Shape {
        name: "16-groups-0-members",
        groups: 16,
        members: 0,
    },
    Shape {
        name: "16-groups-128-members",
        groups: 16,
        members: 128,
    },
    Shape {
        name: "16-groups-8192-members",
        groups: 16,
        members: 8192,
    },
    Shape {
        name: "256-groups-8192-members",
        groups: 256,
        members: 8192,
    },
];

impl Shape {
    fn changes(&self) -> Vec<TaskGroupChange> {
        let mut changes = Vec::new();
        for number in 0..self.groups {
            changes.push(TaskGroupChange::Create {
                name: require(format!("group_{number}").parse()),
                parent: (number % 4 != 0).then(|| require(format!("group_{}", number - 1).parse())),
            });
        }
        for number in 1..=self.members {
            let task: TaskId = require(format!("FOO-{number:04}").parse());
            changes.push(TaskGroupChange::Assign {
                task: task.clone(),
                group: Some(require(
                    format!("group_{}", usize::from(number) % self.groups).parse(),
                )),
            });
            changes.push(TaskGroupChange::ChooseFold {
                task,
                choice: Some(FoldChoice::from_followup(number % 2 != 0)),
            });
        }
        changes
    }
}

struct TaskGroupingWorkload {
    fixture: Fixture,
    tasks: ObsidianStore,
    groups: SqliteTaskGroupStore,
    inspection: GetTaskInspection,
}

impl TaskGroupingWorkload {
    fn new(shape: Shape) -> Self {
        let fixture = Fixture::new();
        let project = fixture.add(fixture.fields("FOO", "task grouping"));
        let directory = fixture.directory.path().join("tasks/FOO");
        require(fs::create_dir_all(&directory));
        require(fs::write(directory.join("FOO-0003.md"), TASK_SOURCE));
        let groups = SqliteTaskGroupStore::new(fixture.pool.clone());
        require(
            fixture
                .runtime
                .block_on(groups.apply_task_group_changes(&project.id, &shape.changes())),
        );
        let tasks = ObsidianStore::with_watched_tasks(fixture.home.clone());
        Self {
            fixture,
            tasks,
            groups,
            inspection: GetTaskInspection {
                id: require("FOO-0003".parse()),
                include_body: false,
            },
        }
    }

    fn record(&self) -> GroupedTaskRecord {
        require(self.fixture.runtime.block_on(get_task_record::execute(
            &self.inspection.id,
            &self.tasks,
            &self.fixture.store,
            &self.groups,
        )))
    }

    fn inspect(&self) -> TaskInspection {
        require(self.fixture.runtime.block_on(get_task_inspection::execute(
            &self.inspection,
            &self.tasks,
            &self.fixture.store,
            &self.groups,
        )))
    }

    fn validate(&self, shape: Shape) -> (GroupedTaskRecord, TaskInspection) {
        let record = self.record();
        assert_eq!(record.record.id, self.inspection.id);
        assert_eq!(record.record.source, TASK_SOURCE);
        assert_eq!(record.record.body, "\nA small authored body.\n");
        let (group, fold) = if shape.members == 0 {
            (None, None)
        } else {
            (
                Some(require("group_0/group_1/group_2/group_3".parse())),
                Some(FoldChoice::Followup),
            )
        };
        assert_eq!(record.group, group);
        assert_eq!(record.fold_choice, fold);
        let inspection = self.inspect();
        assert_eq!(inspection.id, record.record.id);
        assert_eq!(inspection.revision, record.record.revision);
        assert_eq!(inspection.locator, record.record.locator);
        assert_eq!(inspection.attachments, record.record.attachments);
        assert_eq!(inspection.group, record.group);
        assert_eq!(inspection.fold_choice, record.fold_choice);
        assert_eq!(inspection.body, None);
        assert_eq!(
            inspection.metadata,
            TaskInspectionOutcome::Valid(require(record.record.parse_metadata()))
        );
        (record, inspection)
    }
}

pub(super) fn benchmarks(criterion: &mut Criterion) {
    eprintln!(
        "task-record-grouping fixture_schema=1 sqlite_journal=wal project_cache=primed task_discovery=watched-primed filesystem_cache=warm task_files=1 retained_rows=members-and-folds"
    );
    let mut group = criterion.benchmark_group("project-store/task-record-grouping");
    for shape in SHAPES {
        let workload = TaskGroupingWorkload::new(shape);
        let (record, inspection) = workload.validate(shape);
        group.bench_function(BenchmarkId::from_parameter(shape.name), |bencher| {
            bencher.iter(|| black_box(workload.record()));
        });
        assert_eq!(workload.record(), record);
        assert_eq!(workload.inspect(), inspection);
    }
    group.finish();
}
