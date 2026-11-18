use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    hint::black_box,
    num::NonZeroUsize,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use criterion::{BenchmarkId, Criterion, SamplingMode, Throughput};
use pwf_application::{
    ports::{
        task_change_log::{NewTaskRequest, TaskChangeLog, TaskChangeLogError, TaskChangeSnapshot},
        task_file_observer::TaskFileObserver as _,
    },
    task::import_task_file_changes::{self, ImportTaskFileChanges, ImportedTaskFileChanges},
};
use pwf_infra::{database, obsidian::ObsidianStore, task_change_log::SqliteTaskChangeLog};
use pwf_models::{
    project::{
        HomeDirectory, Project, ProjectName, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
    },
    task::TaskId,
};
use pwf_wire::change::{
    ChangeSeq, NewTaskChange, RecordedTaskRequest, RequestId, TaskChange, TaskChangeKind,
    TaskChangeOrigin,
};
use tempfile::TempDir;

use super::{
    fixture::{DocumentSize, require, temporary_directory},
    store_fixture::task_source,
};

#[derive(Clone, Copy)]
struct Shape {
    name: &'static str,
    tasks: usize,
    versions: usize,
    drift: Option<usize>,
}

const SHAPES: [Shape; 10] = [
    Shape {
        name: "empty",
        tasks: 0,
        versions: 0,
        drift: None,
    },
    Shape {
        name: "200-unlogged",
        tasks: 200,
        versions: 0,
        drift: None,
    },
    Shape {
        name: "200-matching",
        tasks: 200,
        versions: 1,
        drift: None,
    },
    Shape {
        name: "2048-unlogged",
        tasks: 2048,
        versions: 0,
        drift: None,
    },
    Shape {
        name: "2048-matching",
        tasks: 2048,
        versions: 1,
        drift: None,
    },
    Shape {
        name: "2048-history",
        tasks: 2048,
        versions: 4,
        drift: None,
    },
    Shape {
        name: "2048-first-drift",
        tasks: 2048,
        versions: 4,
        drift: Some(1),
    },
    Shape {
        name: "2048-second-drift",
        tasks: 2048,
        versions: 4,
        drift: Some(2),
    },
    Shape {
        name: "2048-last-drift",
        tasks: 2048,
        versions: 4,
        drift: Some(2048),
    },
    Shape {
        name: "4096-history",
        tasks: 4096,
        versions: 4,
        drift: None,
    },
];

struct Workload {
    runtime: tokio::runtime::Runtime,
    pool: sqlx::SqlitePool,
    log: SqliteTaskChangeLog,
    files: ObsidianStore,
    project: Project,
    shape: Shape,
    history_head: i64,
    _directory: TempDir,
}

impl Workload {
    fn new(shape: Shape) -> Self {
        let directory = temporary_directory("startup-import-");
        let tasks = directory.path().join("tasks");
        require(fs::create_dir(&tasks), "creating startup tasks directory");
        for number in 1..=shape.tasks {
            require(
                fs::write(
                    tasks.join(format!("PWF-{number:04}.md")),
                    task_source(number, DocumentSize::Small),
                ),
                "writing startup task",
            );
        }
        let project = startup_project(&tasks);
        let files = ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
        let observed = require(
            files.observe_task_files(&project),
            "observing startup fixture",
        );
        assert_eq!(observed.files.len(), shape.tasks);
        assert!(observed.complete);
        let runtime = require(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build(),
            "building startup runtime",
        );
        let pool = runtime.block_on(async {
            let path = directory.path().join("history.sqlite3");
            let migrations = require(
                database::build_migration_pool(&path).await,
                "opening startup migration pool",
            );
            require(
                database::migrate_database(&migrations).await,
                "migrating startup database",
            );
            migrations.close().await;
            require(
                database::build_pool(&path).await,
                "opening startup history pool",
            )
        });
        let rows: Vec<_> = observed
            .files
            .iter()
            .map(|(id, file)| serde_json::json!([id.as_ref(), file.revision.as_ref()]))
            .collect();
        if shape.versions > 0 {
            let rows = require(serde_json::to_string(&rows), "encoding startup history");
            let versions = require(
                i64::try_from(shape.versions),
                "converting startup history depth",
            );
            runtime.block_on(seed_history(&pool, versions, &rows));
        }
        if let Some(number) = shape.drift {
            require(
                fs::write(
                    tasks.join(format!("PWF-{number:04}.md")),
                    format!(
                        "{}External offline edit.\n",
                        task_source(number, DocumentSize::Small)
                    ),
                ),
                "editing startup task outside the server",
            );
        }
        let history_head = runtime.block_on(async {
            require(
                sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) FROM task_changes")
                    .fetch_one(&pool)
                    .await,
                "reading startup seed head",
            )
        });
        let log = SqliteTaskChangeLog::new(pool.clone());
        Self {
            runtime,
            pool,
            log,
            files,
            project,
            shape,
            history_head,
            _directory: directory,
        }
    }

    fn import(&self, log: &impl TaskChangeLog) -> ImportedTaskFileChanges {
        require(
            self.runtime.block_on(import_task_file_changes::execute(
                ImportTaskFileChanges {
                    project: &self.project,
                    previous: None,
                },
                &self.files,
                log,
            )),
            "importing startup task files",
        )
    }

    fn reset(&self) {
        if self.shape.drift.is_some() {
            self.runtime.block_on(async {
                require(
                    sqlx::query("DELETE FROM task_changes WHERE seq > ?")
                        .bind(self.history_head)
                        .execute(&self.pool)
                        .await,
                    "resetting startup append",
                );
            });
        }
    }

    fn measure(&self, iterations: u64) -> Duration {
        let mut elapsed = Duration::ZERO;
        for _ in 0..iterations {
            let start = Instant::now();
            let imported = black_box(self.import(&self.log));
            elapsed += start.elapsed();
            self.validate(&imported);
            self.reset();
        }
        elapsed
    }

    fn validate(&self, imported: &ImportedTaskFileChanges) {
        assert_eq!(imported.observed.files.len(), self.shape.tasks);
        assert!(imported.observed.complete);
        assert_eq!(
            imported.changes.len(),
            usize::from(self.shape.drift.is_some())
        );
        if let Some(number) = self.shape.drift {
            assert_eq!(
                imported.changes[0].task_id.as_ref(),
                format!("PWF-{number:04}")
            );
            assert_eq!(imported.changes[0].kind, TaskChangeKind::Updated);
            assert_eq!(imported.changes[0].origin, TaskChangeOrigin::File);
        }
    }

    fn validated(shape: Shape) -> Self {
        let workload = Self::new(shape);
        let counted = CountedLog {
            inner: workload.log.clone(),
            lookups: AtomicUsize::new(0),
            appends: AtomicUsize::new(0),
        };
        let imported = workload.import(&counted);
        workload.validate(&imported);
        workload.reset();
        eprintln!(
            "startup-import fixture_schema=1 case={} tasks={} history_rows={} lookup_queries={} appends={} cache=warm sqlite=wal",
            shape.name,
            shape.tasks,
            shape.tasks * shape.versions,
            counted.lookups.load(Ordering::Relaxed),
            counted.appends.load(Ordering::Relaxed)
        );
        workload
    }
}

fn startup_project(tasks: &Path) -> Project {
    Project {
        id: require("PWF".parse(), "constructing startup project ID"),
        title: require(
            ProjectName::try_new("startup benchmark"),
            "constructing startup project title",
        ),
        source: None,
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            require(
                ProjectTasksPath::try_new(tasks.to_string_lossy()),
                "constructing startup tasks path",
            ),
        ),
        obsidian_vault: None,
        created_at: require(
            "2026-09-01T00:00:00Z".parse(),
            "constructing startup timestamp",
        ),
        is_paused: false,
        snapshot_enabled: false,
        landing: pwf_models::project::ProjectLanding::Off,
    }
}

async fn seed_history(pool: &sqlx::SqlitePool, versions: i64, rows: &str) {
    require(sqlx::query(
        "WITH RECURSIVE versions(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM versions WHERE n < ?)
        INSERT INTO task_changes (task_id, kind, status, revision, origin)
        SELECT json_extract(entry.value, '$[0]'), 'updated', 'active',
            CASE WHEN versions.n = ? THEN json_extract(entry.value, '$[1]') ELSE ? END, 'request'
        FROM versions CROSS JOIN json_each(?) AS entry ORDER BY versions.n, entry.key",
    ).bind(versions).bind(versions).bind("ab".repeat(32)).bind(rows).execute(pool).await, "seeding startup history");
}

struct CountedLog {
    inner: SqliteTaskChangeLog,
    lookups: AtomicUsize,
    appends: AtomicUsize,
}

impl TaskChangeLog for CountedLog {
    async fn find_request(
        &self,
        id: &RequestId,
    ) -> Result<Option<RecordedTaskRequest>, TaskChangeLogError> {
        self.inner.find_request(id).await
    }

    async fn record(
        &self,
        change: NewTaskChange,
        request: Option<NewTaskRequest>,
    ) -> Result<TaskChange, TaskChangeLogError> {
        self.appends.fetch_add(1, Ordering::Relaxed);
        self.inner.record(change, request).await
    }

    async fn latest_change(&self, id: &TaskId) -> Result<Option<TaskChange>, TaskChangeLogError> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        self.inner.latest_change(id).await
    }

    async fn latest_changes(
        &self,
        ids: &BTreeSet<TaskId>,
    ) -> Result<BTreeMap<TaskId, TaskChange>, TaskChangeLogError> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        self.inner.latest_changes(ids).await
    }

    async fn read_page(
        &self,
        after: Option<ChangeSeq>,
        limit: NonZeroUsize,
    ) -> Result<TaskChangeSnapshot, TaskChangeLogError> {
        self.inner.read_page(after, limit).await
    }
}

pub fn benchmark(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("obsidian-store-io/startup-import");
    group
        .sample_size(20)
        .sampling_mode(SamplingMode::Flat)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2));
    for shape in SHAPES {
        group.throughput(Throughput::Elements(shape.tasks as u64));
        let workload = OnceCell::new();
        group.bench_with_input(
            BenchmarkId::from_parameter(shape.name),
            &shape,
            |bencher, shape| {
                let workload = workload.get_or_init(|| Workload::validated(*shape));
                bencher.iter_custom(|iterations| workload.measure(iterations));
            },
        );
    }
    group.finish();
}
