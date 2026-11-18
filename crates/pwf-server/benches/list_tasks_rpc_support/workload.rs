use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use anyhow::{Context as _, ensure};
use pwf_client::{
    pb::{self, ListDetail, ListTasksRequest},
    task::{TaskClaimStream, TaskClient},
};
use pwf_wire::task::TaskPageSize;

use super::fixture::{FixtureManifest, PreparedFixture, WorkloadSpec, prepare};
use crate::server::TestServer;

const SERVER_SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(2);

pub struct ListTasksRpcWorkload {
    server: TestServer,
    task_client: TaskClient,
    request: ListTasksRequest,
    task_ids_expected: BTreeSet<String>,
    page_count_expected: usize,
    search_request: pb::SearchTasksRequest,
    claims: Vec<TaskClaimStream>,
    claims_expected: BTreeMap<String, pb::TaskClaim>,
}

pub struct ListTasksRpcMeasurement {
    tasks: Vec<pb::ListedTask>,
    page_count: usize,
}

impl ListTasksRpcWorkload {
    pub async fn start(
        manifest: &FixtureManifest,
        workload: &WorkloadSpec,
    ) -> anyhow::Result<Self> {
        let server = TestServer::start(SERVER_SHUTDOWN_GRACE_PERIOD).await?;
        if let Some(order) = workload.order() {
            std::fs::write(
                server.root.path().join("config.toml"),
                format!("default_sort_order = \"{order}\"\n"),
            )?;
        }
        let prepared = prepare(
            server.root.path(),
            workload,
            manifest.task_body_line_count(),
        )?;
        register_projects(&server, &prepared).await?;
        let task_client = server.client.task();

        Ok(Self {
            server,
            task_client,
            request: list_tasks_request()?,
            task_ids_expected: prepared.task_ids_expected,
            page_count_expected: workload.page_count_expected(),
            search_request: pb::SearchTasksRequest {
                text: "benchmark".into(),
                field: pb::TaskSearchField::Title as i32,
                limit: Some(u64::try_from(workload.task_count_total())?),
                detail: ListDetail::Summary as i32,
                ..Default::default()
            },
            claims: Vec::new(),
            claims_expected: BTreeMap::new(),
        })
    }

    pub async fn measure(&self) -> anyhow::Result<ListTasksRpcMeasurement> {
        let mut request = self.request.clone();
        let mut tasks = Vec::with_capacity(self.task_ids_expected.len());
        for page_count in 1..=self.page_count_expected {
            let mut response = self
                .task_client
                .list_tasks(request.clone())
                .await
                .context("request task-list page")?;
            tasks.append(&mut response.tasks);
            match response.next_page_token {
                None => return Ok(ListTasksRpcMeasurement { tasks, page_count }),
                Some(token) if page_count < self.page_count_expected => {
                    request.page_token = Some(token);
                }
                Some(_) => anyhow::bail!(
                    "task-list response exceeded the expected {} pages",
                    self.page_count_expected
                ),
            }
        }
        anyhow::bail!("task-list response did not produce a final page")
    }

    pub async fn hold_claims(&mut self, count: usize) -> anyhow::Result<()> {
        let listed = self.measure().await?;
        for task in listed
            .tasks
            .into_iter()
            .filter(|task| task.status == pb::TaskStatus::Active as i32)
            .take(count)
        {
            let mut stream = self
                .task_client
                .claim_task(pb::ClaimTaskRequest {
                    task_id: task.id.clone(),
                    agent: "benchmark".into(),
                    ..Default::default()
                })
                .await?;
            let Some(pb::claim_task_response::Event::Granted(claim)) =
                stream.next().await?.and_then(|response| response.event)
            else {
                anyhow::bail!("benchmark task claim was not granted");
            };
            self.claims_expected.insert(task.id, claim);
            self.claims.push(stream);
        }
        ensure!(
            self.claims.len() == count,
            "fixture has fewer than {count} active tasks"
        );
        Ok(())
    }

    pub async fn measure_search(&self) -> anyhow::Result<pb::SearchTasksResponse> {
        self.task_client
            .search_tasks(self.search_request.clone())
            .await
            .context("request claimed task search")
    }

    pub fn validate_search(&self, response: &pb::SearchTasksResponse) -> anyhow::Result<()> {
        ensure!(
            response.complete && response.hidden == 0,
            "task search did not return all matches"
        );
        ensure!(
            response.found.len() == self.task_ids_expected.len(),
            "task search returned an unexpected match count"
        );
        let mut ids = BTreeSet::new();
        for found in &response.found {
            let task = found
                .task
                .as_ref()
                .context("task search omitted a matched task")?;
            ensure!(
                ids.insert(task.id.clone()),
                "task search returned a duplicate task"
            );
            self.validate_claim(task)?;
        }
        ensure!(
            ids == self.task_ids_expected,
            "task search returned unexpected tasks"
        );
        Ok(())
    }

    fn validate_claim(&self, task: &pb::ListedTask) -> anyhow::Result<()> {
        ensure!(
            task.claim.as_ref() == self.claims_expected.get(&task.id),
            "task {} returned an unexpected claim",
            task.id
        );
        Ok(())
    }

    pub fn validate(&self, measurement: &ListTasksRpcMeasurement) -> anyhow::Result<()> {
        ensure!(
            measurement.page_count == self.page_count_expected,
            "task-list returned {} pages instead of {}",
            measurement.page_count,
            self.page_count_expected
        );
        ensure!(
            measurement.tasks.len() == self.task_ids_expected.len(),
            "task-list returned {} tasks instead of {}",
            measurement.tasks.len(),
            self.task_ids_expected.len()
        );
        for task in &measurement.tasks {
            self.validate_claim(task)?;
        }
        let task_ids_actual = measurement
            .tasks
            .iter()
            .map(|task| task.id.clone())
            .collect::<BTreeSet<_>>();
        ensure!(
            task_ids_actual.len() == measurement.tasks.len(),
            "task-list returned duplicate task IDs"
        );
        ensure!(
            task_ids_actual == self.task_ids_expected,
            "task-list returned an unexpected task set"
        );
        Ok(())
    }

    pub async fn finish(self) -> anyhow::Result<()> {
        self.server.finish().await
    }
}

async fn register_projects(server: &TestServer, prepared: &PreparedFixture) -> anyhow::Result<()> {
    let client = server.client.project();
    for project in &prepared.projects {
        let response = client
            .add_project(pb::AddProjectRequest {
                fields: Some(pb::ProjectFields {
                    obsidian_vault: None,
                    snapshot_enabled: false,
                    id: project.id.to_string(),
                    title: project.title.to_string(),
                    source_kind: Some("directory".to_string()),
                    source_value: Some(project.source_path.to_string_lossy().into_owned()),
                    tasks_kind: "directory".to_string(),
                    tasks_path: project.tasks_path.to_string_lossy().into_owned(),
                }),
            })
            .await
            .with_context(|| format!("register benchmark project {}", project.id))?;
        ensure!(
            response.id == project.id.as_ref(),
            "registered project returned ID {:?} instead of {}",
            response.id,
            project.id
        );
    }
    Ok(())
}

fn list_tasks_request() -> anyhow::Result<ListTasksRequest> {
    Ok(ListTasksRequest {
        include_paused_projects: false,
        project_scope: Vec::new(),
        project_id: None,
        all: true,
        number: None,
        effort: None,
        tags: Vec::new(),
        order: None,
        status: None,
        detail: ListDetail::Summary as i32,
        priority: None,
        page_size: u32::try_from(TaskPageSize::MAX).context("convert task-list page size")?,
        page_token: None,
        claimed: false,
        folding: pb::TaskListFolding::Flat as i32,
        group: None,
    })
}
