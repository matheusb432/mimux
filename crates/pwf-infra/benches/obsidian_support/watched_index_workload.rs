use std::{fs, path::PathBuf, time::Duration};

use pwf_application::ports::task_vault::{TaskSummaryRecord, TaskVault as _};
use pwf_infra::obsidian::ObsidianStore;
use pwf_models::project::{
    HomeDirectory, Project, ProjectId, ProjectName, ProjectTasks, ProjectTasksKind,
    ProjectTasksPath,
};

use super::fixture::require;

const PROJECT_COUNT: usize = 64;
const TASK_COUNT_PER_PROJECT: usize = 32;

pub(super) struct WatchedIndexWorkload {
    _directory: tempfile::TempDir,
    store: ObsidianStore,
    projects: Vec<Project>,
    edited_path: PathBuf,
    edited_title: &'static str,
}

impl WatchedIndexWorkload {
    pub(super) fn new() -> Self {
        let directory = require(tempfile::tempdir(), "creating watched-index fixture");
        let store =
            ObsidianStore::with_watched_tasks(HomeDirectory::new(directory.path().to_path_buf()));
        let mut projects = Vec::with_capacity(PROJECT_COUNT);
        for number in 0..PROJECT_COUNT {
            let suffix =
                char::from(b'A' + require(u8::try_from(number % 26), "converting project suffix"));
            let prefix =
                char::from(b'A' + require(u8::try_from(number / 26), "converting project prefix"));
            let id = require(
                ProjectId::try_new(format!("B{prefix}{suffix}")),
                "creating project ID",
            );
            let path = directory.path().join(id.as_ref()).join("tasks");
            require(fs::create_dir_all(&path), "creating watched task directory");
            for task_number in 1..=TASK_COUNT_PER_PROJECT {
                require(
                    fs::write(
                        path.join(format!("{id}-{task_number:04}.md")),
                        source(&format!("{id}-{task_number:04}"), "original title"),
                    ),
                    "writing watched task fixture",
                );
            }
            projects.push(Project {
                obsidian_vault: None,
                id,
                title: require(
                    ProjectName::try_new(format!("benchmark-{number:02}")),
                    "creating project name",
                ),
                source: None,
                tasks: ProjectTasks::new(
                    ProjectTasksKind::Directory,
                    require(
                        ProjectTasksPath::try_new(path.to_string_lossy().into_owned()),
                        "creating task path",
                    ),
                ),
                created_at: require("2026-09-13T00:00:00Z".parse(), "creating project timestamp"),
                is_paused: false,
                snapshot_enabled: false,
                landing: pwf_models::project::ProjectLanding::Off,
            });
        }
        let edited_path = directory.path().join("BAA/tasks/BAA-0001.md");
        let workload = Self {
            _directory: directory,
            store,
            projects,
            edited_path,
            edited_title: "original title",
        };
        workload.validate(&workload.list());
        workload
    }

    pub(super) fn edit_and_settle(&mut self) {
        self.edited_title = if self.edited_title == "first edited title" {
            "other edited title"
        } else {
            "first edited title"
        };
        require(
            fs::write(&self.edited_path, source("BAA-0001", self.edited_title)),
            "editing one watched project",
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    pub(super) fn list(&self) -> Vec<TaskSummaryRecord> {
        self.projects
            .iter()
            .flat_map(|project| {
                require(
                    self.store.list_task_summaries(project),
                    "listing watched summaries",
                )
            })
            .collect()
    }

    pub(super) fn validate(&self, summaries: &[TaskSummaryRecord]) {
        assert_eq!(summaries.len(), PROJECT_COUNT * TASK_COUNT_PER_PROJECT);
        for (project_number, project) in self.projects.iter().enumerate() {
            for task_number in 1..=TASK_COUNT_PER_PROJECT {
                let summary = &summaries[project_number * TASK_COUNT_PER_PROJECT + task_number - 1];
                assert_eq!(
                    summary.id.as_ref(),
                    format!("{}-{task_number:04}", project.id)
                );
                assert_eq!(
                    summary.title,
                    if project_number == 0 && task_number == 1 {
                        self.edited_title
                    } else {
                        "original title"
                    }
                );
            }
        }
    }
}

fn source(id: &str, title: &str) -> String {
    format!("---\nid: {id}\ntitle: {title}\nstatus: active\n---\n\nSynthetic task body.\n")
}
