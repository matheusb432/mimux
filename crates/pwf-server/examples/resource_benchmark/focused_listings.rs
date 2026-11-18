use std::{fs, path::Path, time::Instant};

use anyhow::{Context as _, Result, ensure};
use pwf_client::pb;

use super::{
    Case, Configuration, DETAILED_RPC_REPETITIONS, Fixture, RPC_REPETITIONS, Sample, median,
    resources,
};

const DETAILED_RECORDS: usize = 2000;
const DETAILED_BODY_BYTES: usize = 3072;
const PROJECTS: usize = 64;
const PROJECT_RECORDS: usize = 32;
const PROJECT_BODY_BYTES: usize = 512;
const PAGE_SIZE: usize = 256;

#[derive(Clone, Copy)]
pub(super) enum Mode {
    DetailedCapped,
    ManyProjects,
}

impl Mode {
    pub(super) fn artifact(self) -> &'static str {
        match self {
            Self::DetailedCapped => "detailed-capped",
            Self::ManyProjects => "many-projects",
        }
    }

    pub(super) fn configure(self, configuration: &mut Configuration) {
        configuration.schema = 1;
        configuration.concurrent_readers = 1;
        configuration.formats = vec![self.artifact().into()];
        configuration.workloads = vec![match self {
            Self::DetailedCapped => ("large".into(), DETAILED_RECORDS, DETAILED_BODY_BYTES),
            Self::ManyProjects => (
                "projects64-distinct-parents".into(),
                PROJECTS * PROJECT_RECORDS,
                PROJECT_BODY_BYTES,
            ),
        }];
    }

    pub(super) fn from_configuration(configuration: &Configuration) -> Option<Self> {
        match configuration.formats.as_slice() {
            [mode] if mode == "detailed-capped" => Some(Self::DetailedCapped),
            [mode] if mode == "many-projects" => Some(Self::ManyProjects),
            _ => None,
        }
    }

    pub(super) fn expected_cases(self, samples: usize) -> Vec<(String, usize)> {
        match self {
            Self::DetailedCapped => vec![
                ("large/rpc-detailed-capped".into(), samples),
                ("large/cli-detailed-capped".into(), samples),
                ("large/server-after-cli".into(), 1),
            ],
            Self::ManyProjects => vec![("projects64/rpc-summary-all-pages".into(), samples)],
        }
    }

    pub(super) fn measure(
        self,
        runtime: &tokio::runtime::Runtime,
        binary: &Path,
        server: &Path,
        samples: usize,
    ) -> Result<Vec<Case>> {
        match self {
            Self::DetailedCapped => measure_detailed_capped(runtime, binary, server, samples),
            Self::ManyProjects => measure_many_projects(runtime, binary, server, samples),
        }
    }
}

fn measure_detailed_capped(
    runtime: &tokio::runtime::Runtime,
    binary: &Path,
    server: &Path,
    samples: usize,
) -> Result<Vec<Case>> {
    // Fixture startup primes summaries only, avoiding uncapped detailed allocation history.
    let fixture = runtime.block_on(Fixture::new(
        binary,
        server,
        DETAILED_RECORDS,
        DETAILED_BODY_BYTES,
        false,
    ))?;
    runtime.block_on(measure_detailed(&fixture))?;
    let rpc = (0..samples)
        .map(|_| runtime.block_on(measure_detailed(&fixture)))
        .collect::<Result<Vec<_>>>()?;
    fixture.measure_cli(binary, "detailed-capped")?;
    let cli = (0..samples)
        .map(|_| fixture.measure_cli(binary, "detailed-capped"))
        .collect::<Result<Vec<_>>>()?;
    let (rss_resident_kib, rss_peak_kib) = resources(fixture.server.id())?;
    let cases = vec![
        Case {
            name: "large/rpc-detailed-capped".into(),
            samples: rpc,
        },
        Case {
            name: "large/cli-detailed-capped".into(),
            samples: cli,
        },
        Case {
            name: "large/server-after-cli".into(),
            samples: vec![Sample {
                latency_ms: 0.0,
                rss_peak_kib,
                rss_resident_kib,
                cpu_ms: None,
                server_cpu_ms: None,
            }],
        },
    ];
    print_cases(&cases);
    Ok(cases)
}

fn measure_many_projects(
    runtime: &tokio::runtime::Runtime,
    binary: &Path,
    server: &Path,
    samples: usize,
) -> Result<Vec<Case>> {
    let fixture = runtime.block_on(ManyProjects::new(binary, server))?;
    for _ in 0..RPC_REPETITIONS {
        let tasks = runtime.block_on(fixture.list())?;
        fixture.validate(&tasks)?;
    }
    let samples = (0..samples)
        .map(|_| runtime.block_on(fixture.measure()))
        .collect::<Result<Vec<_>>>()?;
    let cases = vec![Case {
        name: "projects64/rpc-summary-all-pages".into(),
        samples,
    }];
    print_cases(&cases);
    Ok(cases)
}

struct ManyProjects {
    fixture: Fixture,
    task_ids_expected: Vec<String>,
}

impl ManyProjects {
    async fn new(binary: &Path, server: &Path) -> Result<Self> {
        let fixture =
            Fixture::new(binary, server, PROJECT_RECORDS, PROJECT_BODY_BYTES, false).await?;
        let mut task_ids_expected = (1..=PROJECT_RECORDS)
            .map(|number| format!("BEN-{number:04}"))
            .collect::<Vec<_>>();
        for project in 1..PROJECTS {
            let id = format!(
                "B{}{}",
                char::from(b'A' + u8::try_from(project / 26)?),
                char::from(b'A' + u8::try_from(project % 26)?),
            );
            // Each task directory needs its own parent to exercise both watch caps.
            let parent = fixture.root.path().join("projects").join(&id);
            let source_path = parent.join("source");
            let tasks_path = parent.join("tasks");
            fs::create_dir_all(&source_path)?;
            fs::create_dir(&tasks_path)?;
            for number in 1..=PROJECT_RECORDS {
                let task_id = format!("{id}-{number:04}");
                let source =
                    fixture.sources[number - 1].replacen("id: BEN-", &format!("id: {id}-"), 1);
                fs::write(tasks_path.join(format!("{task_id}.md")), source)?;
                task_ids_expected.push(task_id);
            }
            fixture
                .client
                .project()
                .add_project(pb::AddProjectRequest {
                    fields: Some(pb::ProjectFields {
                        id: id.clone(),
                        title: format!("Resource benchmark {project}"),
                        source_kind: Some("directory".into()),
                        source_value: Some(source_path.to_string_lossy().into_owned()),
                        tasks_kind: "directory".into(),
                        tasks_path: tasks_path.to_string_lossy().into_owned(),
                        obsidian_vault: None,
                        snapshot_enabled: false,
                    }),
                })
                .await?;
        }
        task_ids_expected.sort_by(|left, right| {
            left.rsplit('-')
                .next()
                .cmp(&right.rsplit('-').next())
                .then_with(|| left.cmp(right))
        });
        task_ids_expected.reverse();
        Ok(Self {
            fixture,
            task_ids_expected,
        })
    }

    async fn list(&self) -> Result<Vec<pb::ListedTask>> {
        let mut request = pb::ListTasksRequest {
            all: true,
            detail: pb::ListDetail::Summary as i32,
            page_size: u32::try_from(PAGE_SIZE)?,
            order: Some(pb::OrderSpec {
                field: pb::OrderField::Id as i32,
                direction: pb::OrderDirection::Desc as i32,
            }),
            folding: pb::TaskListFolding::Flat as i32,
            ..Default::default()
        };
        let client = self.fixture.client.task();
        let mut tasks = Vec::with_capacity(PROJECTS * PROJECT_RECORDS);
        for _ in 0..(PROJECTS * PROJECT_RECORDS).div_ceil(PAGE_SIZE) {
            let mut response = client.list_tasks(request.clone()).await?;
            tasks.append(&mut response.tasks);
            match response.next_page_token {
                None => return Ok(tasks),
                Some(token) => request.page_token = Some(token),
            }
        }
        anyhow::bail!("All-project summary listing exceeded the expected page count")
    }

    fn validate(&self, tasks: &[pb::ListedTask]) -> Result<()> {
        ensure!(
            tasks.len() == self.task_ids_expected.len(),
            "All-project summary count changed"
        );
        for (task, id) in tasks.iter().zip(&self.task_ids_expected) {
            ensure!(
                &task.id == id,
                "All-project summary order or task set changed"
            );
            ensure!(
                task.source.is_none() && task.body.is_empty(),
                "Summary listing included full content"
            );
        }
        Ok(())
    }

    async fn measure(&self) -> Result<Sample> {
        let mut results = Vec::with_capacity(RPC_REPETITIONS as usize);
        let started = Instant::now();
        for _ in 0..RPC_REPETITIONS {
            results.push(self.list().await?);
        }
        let latency_ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(RPC_REPETITIONS);
        let (rss_resident_kib, rss_peak_kib) = resources(self.fixture.server.id())?;
        for tasks in results {
            self.validate(&tasks)?;
        }
        Ok(Sample {
            latency_ms,
            rss_peak_kib,
            rss_resident_kib,
            cpu_ms: None,
            server_cpu_ms: None,
        })
    }
}

fn print_cases(cases: &[Case]) {
    for case in cases {
        let latency = median(case.samples.iter().map(|sample| sample.latency_ms));
        let peak = median(
            case.samples
                .iter()
                .map(|sample| f64::from(sample.rss_peak_kib)),
        );
        if case
            .samples
            .iter()
            .all(|sample| sample.rss_resident_kib > 0)
        {
            println!(
                "{}: {latency:.2} ms, {:.0} KiB server RSS, {peak:.0} KiB server peak RSS",
                case.name,
                median(
                    case.samples
                        .iter()
                        .map(|sample| f64::from(sample.rss_resident_kib))
                ),
            );
        } else {
            println!("{}: {latency:.2} ms, {peak:.0} KiB CLI peak RSS", case.name);
        }
    }
}

async fn detailed_list(fixture: &Fixture) -> Result<pb::ListTasksResponse> {
    Ok(fixture
        .client
        .task()
        .list_tasks(pb::ListTasksRequest {
            project_id: Some("BEN".into()),
            detail: pb::ListDetail::Detailed as i32,
            folding: pb::TaskListFolding::Flat as i32,
            ..Default::default()
        })
        .await?)
}

async fn measure_detailed(fixture: &Fixture) -> Result<Sample> {
    let started = Instant::now();
    let mut results = Vec::new();
    for _ in 0..DETAILED_RPC_REPETITIONS {
        results.push(detailed_list(fixture).await?);
    }
    let latency_ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(DETAILED_RPC_REPETITIONS);
    let (rss_resident_kib, rss_peak_kib) = resources(fixture.server.id())?;
    for response in results {
        ensure!(
            response.tasks.len() == 10,
            "Capped detailed RPC count changed"
        );
        ensure!(
            response.hidden == (DETAILED_RECORDS - 10) as u64,
            "Capped detailed RPC hidden count changed"
        );
        ensure!(
            response.next_page_token.is_none(),
            "Capped detailed RPC unexpectedly paginated"
        );
        for (task, number) in response.tasks.iter().zip((1..=DETAILED_RECORDS).rev()) {
            let source = &fixture.sources[number - 1];
            let body = source
                .split_once("\n---\n")
                .context("Missing fixture body")?
                .1;
            ensure!(
                task.id == format!("BEN-{number:04}"),
                "Capped detailed RPC order changed"
            );
            ensure!(
                task.source.as_ref() == Some(source),
                "Capped detailed RPC changed source bytes"
            );
            ensure!(task.body == body, "Capped detailed RPC changed body bytes");
        }
    }
    Ok(Sample {
        latency_ms,
        rss_peak_kib,
        rss_resident_kib,
        cpu_ms: None,
        server_cpu_ms: None,
    })
}
