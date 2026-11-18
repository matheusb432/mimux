use std::{
    hint::black_box,
    time::{Duration, Instant},
};

use criterion::{BenchmarkId, Criterion, Throughput};
use pwf_application::{
    ports::{
        project_store::ProjectStore as _,
        replica_store::ReplicaStore as _,
        task_groups::{TaskGroupChange, TaskGroupStore as _},
    },
    replication::LocalReplica,
};
use pwf_infra::{
    project_store::replica::SqliteReplicaStore, task_group_store::SqliteTaskGroupStore,
};
use pwf_models::{
    change::BoxName,
    task::{FoldChoice, TaskId},
};
use pwf_wire::{project::ProjectStatusFilter, replication::ReplicaState};

use super::{Fixture, require};

#[derive(Clone, Copy)]
struct Shape {
    name: &'static str,
    projects: usize,
    groups_per_project: usize,
    tasks_per_project: u16,
}

const SHAPES: [Shape; 2] = [
    Shape {
        name: "small-4-projects-128-tasks",
        projects: 4,
        groups_per_project: 4,
        tasks_per_project: 32,
    },
    Shape {
        name: "large-64-projects-8192-tasks",
        projects: 64,
        groups_per_project: 16,
        tasks_per_project: 128,
    },
];

impl Shape {
    fn seed_project(
        &self,
        fixture: &Fixture,
        groups: &SqliteTaskGroupStore,
        project_number: usize,
    ) {
        let prefix = char::from(b'A' + require(u8::try_from(project_number / 26)));
        let suffix = char::from(b'A' + require(u8::try_from(project_number % 26)));
        let id = format!("R{prefix}{suffix}");
        let project = fixture.add(fixture.fields(&id, &format!("replica-{project_number}")));
        let mut changes = Vec::new();
        for group_number in 0..self.groups_per_project {
            changes.push(TaskGroupChange::Create {
                name: require(format!("group_{group_number}").parse()),
                parent: (group_number % 4 != 0)
                    .then(|| require(format!("group_{}", group_number - 1).parse())),
            });
        }
        for task_number in 1..=self.tasks_per_project {
            let task: TaskId = require(format!("{id}-{task_number:04}").parse());
            changes.push(TaskGroupChange::Assign {
                task: task.clone(),
                group: Some(require(
                    format!(
                        "group_{}",
                        usize::from(task_number) % self.groups_per_project
                    )
                    .parse(),
                )),
            });
            changes.push(TaskGroupChange::ChooseFold {
                task,
                choice: Some(FoldChoice::from_followup(task_number % 2 != 0)),
            });
        }
        require(
            fixture
                .runtime
                .block_on(groups.apply_task_group_changes(&project.id, &changes)),
        );
        let highest = require(format!("{id}-{:04}", self.tasks_per_project).parse());
        require(
            fixture.runtime.block_on(
                fixture
                    .store
                    .advance_task_sequence(&project.id, Some(&highest)),
            ),
        );
    }
}

struct ReplicaWorkload {
    fixture: Fixture,
    replica: SqliteReplicaStore,
    peer: ReplicaState,
    expected: LocalReplica,
    clock: i64,
}

impl ReplicaWorkload {
    fn new(shape: Shape) -> Self {
        let fixture = Fixture::new();
        let replica = SqliteReplicaStore::new(
            fixture.store.clone(),
            fixture.home.clone(),
            Some(require(BoxName::try_new("local"))),
        );
        require(fixture.runtime.block_on(replica.record_local_changes()));
        let groups = SqliteTaskGroupStore::new(fixture.pool.clone());
        for project_number in 0..shape.projects {
            shape.seed_project(&fixture, &groups, project_number);
        }
        let local = require(fixture.runtime.block_on(replica.read_replica()));
        assert_eq!(local.entries.projects.len(), shape.projects);
        assert_eq!(local.entries.project_pauses.len(), shape.projects);
        assert_eq!(local.entries.project_snapshots.len(), shape.projects);
        assert_eq!(
            local.entries.task_groups.len(),
            shape.projects * shape.groups_per_project
        );
        let tasks = shape.projects * usize::from(shape.tasks_per_project);
        assert_eq!(local.entries.task_group_members.len(), tasks);
        assert_eq!(local.entries.task_fold_choices.len(), tasks);
        assert_eq!(local.task_sequences.len(), shape.projects);
        assert!(
            local
                .entries
                .projects
                .values()
                .all(|entry| !entry.version.is_legacy())
        );
        let peer = ReplicaState {
            box_name: require(BoxName::try_new("peer")),
            seed_pending: false,
            entries: local.entries,
            task_sequences: local.task_sequences,
        };
        let first = require(
            fixture
                .runtime
                .block_on(replica.merge_replica(&peer, false)),
        );
        assert!(first.first_sync);
        let expected = require(fixture.runtime.block_on(replica.read_replica()));
        let clock = require(
            fixture.runtime.block_on(
                sqlx::query_scalar("SELECT reading FROM replica_clock WHERE id = 1")
                    .fetch_one(&fixture.pool),
            ),
        );
        Self {
            fixture,
            replica,
            peer,
            expected,
            clock,
        }
    }

    fn prime_projects(&self) {
        black_box(require(
            self.fixture.runtime.block_on(
                self.fixture
                    .store
                    .list_projects(ProjectStatusFilter::IncludingPaused),
            ),
        ));
    }

    fn measure_read(&self, iterations: u64) -> Duration {
        let mut elapsed = Duration::ZERO;
        for _ in 0..iterations {
            self.prime_projects();
            let started = Instant::now();
            let local = require(self.fixture.runtime.block_on(self.replica.read_replica()));
            elapsed += started.elapsed();
            black_box(local);
        }
        elapsed
    }

    fn measure_merge(&self, iterations: u64) -> Duration {
        let mut elapsed = Duration::ZERO;
        for _ in 0..iterations {
            self.prime_projects();
            let started = Instant::now();
            let outcome = require(
                self.fixture
                    .runtime
                    .block_on(self.replica.merge_replica(&self.peer, false)),
            );
            elapsed += started.elapsed();
            black_box(outcome);
        }
        elapsed
    }

    fn validate(&self) {
        let outcome = require(
            self.fixture
                .runtime
                .block_on(self.replica.merge_replica(&self.peer, false)),
        );
        assert_eq!(
            outcome,
            pwf_application::replication::merge::MergeOutcome::default()
        );
        assert_eq!(
            require(self.fixture.runtime.block_on(self.replica.read_replica())),
            self.expected
        );
        assert_eq!(
            require(
                self.fixture
                    .runtime
                    .block_on(self.replica.record_local_changes())
            ),
            0
        );
        let clock: i64 = require(
            self.fixture.runtime.block_on(
                sqlx::query_scalar("SELECT reading FROM replica_clock WHERE id = 1")
                    .fetch_one(&self.fixture.pool),
            ),
        );
        assert_eq!(clock, self.clock);
    }
}

pub(super) fn benchmarks(criterion: &mut Criterion) {
    eprintln!(
        "replica-store fixture_schema=1 sqlite_journal=wal project_cache=primed-before-each-operation state=unchanged"
    );
    let mut group = criterion.benchmark_group("project-store/replica");
    for shape in SHAPES {
        let workload = ReplicaWorkload::new(shape);
        workload.validate();
        group.throughput(Throughput::Elements(require(u64::try_from(
            workload.expected.entries.len(),
        ))));
        group.bench_function(BenchmarkId::new("read", shape.name), |bencher| {
            bencher.iter_custom(|iterations| workload.measure_read(iterations));
        });
        workload.validate();
        group.bench_function(BenchmarkId::new("merge", shape.name), |bencher| {
            bencher.iter_custom(|iterations| workload.measure_merge(iterations));
        });
        workload.validate();
    }
    group.finish();
}
