use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail, ensure};
use pwf_client::{PwfClient, pb};
use pwf_models::{
    note::NoteId,
    project::ProjectId,
    settings::{DateTimeFormat, RgbColor, TaskStatusColors},
    task::{TaskId, TaskStatus, TaskTimestamp},
};

use super::WorkerEvent;
use crate::browser::{
    ListTreeBuilder, Project, ProjectScope, Record, RecordId, Snapshot, StatusFilter,
};

const RECORDS_MAX: usize = 10_000;
const SNAPSHOT_BYTES_MAX: usize = 64 * 1024 * 1024;
const FILE_BYTES_MAX: u64 = 4 * 1024 * 1024;
/// Caps task listings; folded listings count top-level rows, whose members come along.
const TASKS_MAX: u32 = 50;
/// Caps the session dispatcher's flat listing at the server's largest page.
const OPEN_TASKS_MAX: u32 = 256;
/// Bounds nesting in the server's tree listing, which folds at most 32 blockers deep inside at
/// most eight levels of groups.
const LIST_DEPTH_MAX: usize = 64;

pub(super) async fn load(
    client: &PwfClient,
    scope: ProjectScope,
    status: StatusFilter,
    id: u64,
    events: &tokio::sync::mpsc::Sender<WorkerEvent>,
) -> Result<Snapshot> {
    let (projects, scope) = resolve_scope(client, scope).await?;
    let _ = events
        .send(WorkerEvent::Projects {
            id,
            projects: projects.clone(),
        })
        .await;
    let TaskRows {
        mut records,
        mut tree,
        hidden: tasks_hidden,
        ..
    } = load_task_records(client, &scope, status).await?;
    let bytes: usize = records.iter().map(Record::bytes).sum();
    ensure!(
        bytes <= SNAPSHOT_BYTES_MAX,
        "Saved content exceeds 64 MiB; select a project before refreshing."
    );
    let notes = list_notes(client, &projects, &scope, records.len()).await?;
    let (mut notes, warnings) =
        tokio::task::spawn_blocking(move || read_notes(notes, bytes)).await??;
    notes.sort_by(|left, right| right.id.as_str().cmp(left.id.as_str()));
    for note in notes {
        tree.push_record(records.len());
        records.push(note);
    }
    Ok(Snapshot {
        scope,
        projects,
        records,
        tree: tree.finish(),
        tasks_hidden,
        warnings,
    })
}

/// The active tasks the session dispatcher lists, in the server's order.
pub(crate) struct OpenTasks {
    /// The resolved scope; never `Directory`.
    pub scope: ProjectScope,
    pub records: Vec<Record>,
    /// Tasks beyond the cap.
    pub hidden: u64,
}

/// Lists one flat page of the scope's active tasks with their preview bodies.
pub(crate) async fn load_open_tasks(client: &PwfClient, scope: ProjectScope) -> Result<OpenTasks> {
    let (_, scope) = resolve_scope(client, scope).await?;
    let format = TaskRecordFormat::read(client).await?;
    let mut request = list_request(
        &scope,
        StatusFilter::Active,
        pb::ListDetail::Preview,
        pb::TaskListFolding::Flat,
    );
    request.number = Some(u64::from(OPEN_TASKS_MAX));
    request.page_size = OPEN_TASKS_MAX;
    let response = client.task().list_tasks(request).await?;
    ensure!(
        response.tasks.len() <= OPEN_TASKS_MAX as usize && response.next_page_token.is_none(),
        "The server exceeded the {OPEN_TASKS_MAX}-task limit."
    );
    let mut bytes = 0;
    let mut records = Vec::with_capacity(response.tasks.len());
    for task in response.tasks {
        bytes += listed_task_bytes(&task);
        ensure!(
            bytes <= SNAPSHOT_BYTES_MAX,
            "Task data exceeds 64 MiB; run pwf session in a project's directory."
        );
        records.push(format.record(task)?);
    }
    Ok(OpenTasks {
        scope,
        records,
        hidden: response.hidden,
    })
}

/// Lists the active projects and resolves a directory scope to the project containing it, or
/// else the default scope.
async fn resolve_scope(
    client: &PwfClient,
    scope: ProjectScope,
) -> Result<(Vec<Project>, ProjectScope)> {
    let projects = client
        .project()
        .list_projects(pb::ListProjectsRequest {
            status: pb::ProjectStatusFilter::ActiveOnly as i32,
        })
        .await?
        .projects;
    ensure!(
        projects.len() <= 1024,
        "Project listing exceeds 1024 projects."
    );
    let default_scope = match scope {
        ProjectScope::Directory(_) => client
            .project()
            .get_default_scope()
            .await?
            .projects()
            .cloned(),
        _ => None,
    };
    let (mut projects, scope) = tokio::task::spawn_blocking(move || {
        let scope = match scope {
            ProjectScope::Directory(directory) => match infer_project(&projects, &directory)? {
                Some(id) => ProjectScope::Project(id),
                None => default_scope.map_or(ProjectScope::All, ProjectScope::Projects),
            },
            resolved => resolved,
        };
        let projects = projects
            .into_iter()
            .map(|project| {
                Ok(Project {
                    id: ProjectId::try_new(project.id)?,
                    title: project.title,
                    tasks_path: expand_home(&project.tasks_path)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok::<_, anyhow::Error>((projects, scope))
    })
    .await??;
    projects.sort_by(|left, right| left.id.cmp(&right.id));
    if let Some(id) = scope.project() {
        ensure!(
            projects.iter().any(|project| &project.id == id),
            "No active project {id}."
        );
    }
    Ok((projects, scope))
}

/// Lists the scope's notes, which follow at most `records_listed` already listed records.
async fn list_notes(
    client: &PwfClient,
    projects: &[Project],
    scope: &ProjectScope,
    records_listed: usize,
) -> Result<Vec<Record>> {
    let mut notes = Vec::new();
    for project in projects {
        if !scope.includes(&project.id) {
            continue;
        }
        let listed = client
            .note()
            .list_notes(pb::ListNotesRequest {
                project_id: project.id.to_string(),
                limit_kind: pb::NoteListLimitKind::AtMost as i32,
                limit: RECORDS_MAX as u64,
            })
            .await?;
        ensure!(
            listed.hidden == 0 && records_listed + notes.len() + listed.notes.len() <= RECORDS_MAX,
            "Record listing exceeds 10000 records; select a project before refreshing."
        );
        for note in listed.notes {
            let id = NoteId::try_new(note.id)?;
            ensure!(
                id.project_id() == &project.id,
                "The server returned a note from another project."
            );
            let path = project.tasks_path.join(format!("{id}.md"));
            let mut record = Record::new(RecordId::Note(id), project.id.clone(), note.title, path);
            record.verified = note.is_verified;
            notes.push(record);
        }
    }
    Ok(notes)
}

/// The user settings that shape a listed task's record.
struct TaskRecordFormat {
    running_color: RgbColor,
    datetime_format: DateTimeFormat,
}

impl TaskRecordFormat {
    async fn read(client: &PwfClient) -> Result<Self> {
        let settings = client.settings().get_user_settings().await?;
        let running_color = match settings
            .task_status_colors
            .context("The server returned settings without task colors.")?
            .running
        {
            Some(color) => RgbColor::new(
                color
                    .red
                    .try_into()
                    .context("Invalid running red color component.")?,
                color
                    .green
                    .try_into()
                    .context("Invalid running green color component.")?,
                color
                    .blue
                    .try_into()
                    .context("Invalid running blue color component.")?,
            ),
            None => TaskStatusColors::default().running(),
        };
        Ok(Self {
            running_color,
            // The server validates the pattern; an older one without it keeps the default.
            datetime_format: DateTimeFormat::try_from(settings.datetime_format).unwrap_or_default(),
        })
    }

    fn record(&self, task: pb::ListedTask) -> Result<Record> {
        let mut record = task_record(task, &self.datetime_format)?;
        record.running_color = self.running_color;
        Ok(record)
    }
}

async fn load_task_records(
    client: &PwfClient,
    scope: &ProjectScope,
    status: StatusFilter,
) -> Result<TaskRows> {
    let format = TaskRecordFormat::read(client).await?;
    let response = client
        .task()
        .list_tasks(list_request(
            scope,
            status,
            pb::ListDetail::Preview,
            pb::TaskListFolding::Tree,
        ))
        .await?;
    ensure!(
        response.rows.len() <= TASKS_MAX as usize && response.next_page_token.is_none(),
        "The server exceeded the 50-row limit."
    );
    let mut rows = TaskRows {
        records: Vec::new(),
        tree: ListTreeBuilder::default(),
        hidden: response.hidden,
        bytes: 0,
    };
    for row in response.rows {
        rows.add_row(row, 0, &mut |task| format.record(task))?;
    }
    Ok(rows)
}

/// A tree listing's tasks, once each in list order, and the rows that fold them.
struct TaskRows {
    records: Vec<Record>,
    tree: ListTreeBuilder,
    /// Top-level rows beyond the cap.
    hidden: u64,
    bytes: usize,
}

impl TaskRows {
    fn add_row(
        &mut self,
        row: pb::TaskListRow,
        depth: usize,
        convert: &mut impl FnMut(pb::ListedTask) -> Result<Record>,
    ) -> Result<()> {
        ensure!(
            depth < LIST_DEPTH_MAX,
            "The server nested task rows more than {LIST_DEPTH_MAX} levels deep."
        );
        match row.row.context("The server returned an empty task row.")? {
            pb::task_list_row::Row::Task(task) => self.add_task(task, depth, convert),
            pb::task_list_row::Row::Group(group) => {
                let representative = group
                    .representative
                    .context("The server returned a group without its representative.")?
                    .id;
                let open = self.tree.open_group(group.path, group.member_count);
                for member in group.members {
                    self.add_row(member, depth + 1, convert)?;
                }
                let representative = self
                    .tree
                    .records_since(&open)
                    .find(|record| self.records[*record].id.as_str() == representative)
                    .context("The server listed a group without its representative.")?;
                self.tree.close_group(open, representative);
                Ok(())
            }
        }
    }

    fn add_task(
        &mut self,
        row: pb::TaskListTaskRow,
        depth: usize,
        convert: &mut impl FnMut(pb::ListedTask) -> Result<Record>,
    ) -> Result<()> {
        ensure!(
            depth < LIST_DEPTH_MAX,
            "The server nested task rows more than {LIST_DEPTH_MAX} levels deep."
        );
        let task = row
            .task
            .context("The server returned a task row without its task.")?;
        self.bytes += listed_task_bytes(&task);
        ensure!(
            self.bytes <= SNAPSHOT_BYTES_MAX,
            "Task data exceeds 64 MiB; select a project before refreshing."
        );
        ensure!(
            self.records.len() < RECORDS_MAX,
            "Record listing exceeds 10000 records; select a project before refreshing."
        );
        let open = self
            .tree
            .open_record(self.records.len(), row.dependent_count);
        self.records.push(convert(task)?);
        for dependent in row.dependents {
            self.add_task(dependent, depth + 1, convert)?;
        }
        self.tree.close(open);
        Ok(())
    }
}

fn listed_task_bytes(task: &pb::ListedTask) -> usize {
    task.body.len()
        + task.source.as_ref().map_or(0, String::len)
        + task.heading.len()
        + task.raw_tags.as_ref().map_or(0, String::len)
}

fn list_request(
    scope: &ProjectScope,
    status: StatusFilter,
    detail: pb::ListDetail,
    folding: pb::TaskListFolding,
) -> pb::ListTasksRequest {
    pb::ListTasksRequest {
        project_id: scope.project().map(ToString::to_string),
        project_scope: match scope {
            ProjectScope::Projects(ids) => ids.iter().map(ToString::to_string).collect(),
            ProjectScope::All | ProjectScope::Project(_) | ProjectScope::Directory(_) => Vec::new(),
        },
        number: Some(u64::from(TASKS_MAX)),
        status: Some(match status {
            StatusFilter::Active => pb::TaskStatusFilter::Active,
            StatusFilter::Backlog => pb::TaskStatusFilter::Backlog,
            StatusFilter::Done => pb::TaskStatusFilter::Done,
            StatusFilter::Cancelled => pb::TaskStatusFilter::Cancelled,
            StatusFilter::All => pb::TaskStatusFilter::All,
        } as i32),
        detail: detail as i32,
        page_size: TASKS_MAX,
        folding: folding as i32,
        ..Default::default()
    }
}

fn infer_project(projects: &[pb::Project], directory: &Path) -> Result<Option<ProjectId>> {
    let directory =
        std::fs::canonicalize(directory).context("Cannot resolve the working directory.")?;
    let mut closest = None;
    let mut depth = 0;
    for project in projects {
        let source = project
            .source_value
            .as_deref()
            .filter(|_| project.source_kind.as_deref() == Some("directory"));
        for raw in [Some(project.tasks_path.as_str()), source]
            .into_iter()
            .flatten()
        {
            let root = expand_home(raw)?;
            let root = std::fs::canonicalize(&root).unwrap_or(root);
            let root_depth = root.components().count();
            if directory.starts_with(&root) && root_depth > depth {
                closest = Some(ProjectId::try_new(project.id.clone())?);
                depth = root_depth;
            }
        }
    }
    Ok(closest)
}

/// Lists one flat page of task summaries, such as blocker candidates.
pub(super) async fn list_tasks<T>(
    client: &PwfClient,
    scope: &ProjectScope,
    status: StatusFilter,
    mut convert: impl FnMut(pb::ListedTask) -> Result<T>,
) -> Result<(Vec<T>, u64)> {
    let mut tasks = Vec::new();
    let mut bytes = 0;
    let response = client
        .task()
        .list_tasks(list_request(
            scope,
            status,
            pb::ListDetail::Summary,
            pb::TaskListFolding::Flat,
        ))
        .await?;
    ensure!(
        response.tasks.len() <= TASKS_MAX as usize && response.next_page_token.is_none(),
        "The server exceeded the 50-task limit."
    );
    for task in response.tasks {
        bytes += listed_task_bytes(&task);
        ensure!(
            bytes <= SNAPSHOT_BYTES_MAX,
            "Task data exceeds 64 MiB; select a project before refreshing."
        );
        tasks.push(convert(task)?);
    }
    Ok((tasks, response.hidden))
}

fn read_notes(mut notes: Vec<Record>, mut bytes: usize) -> Result<(Vec<Record>, Vec<String>)> {
    let mut warnings = Vec::new();
    for record in &mut notes {
        match read_note(&record.path) {
            Ok(body) => record.set_body(body),
            Err(error) => {
                let diagnostic = format!("Cannot preview {}: {error:#}", record.path.display());
                warnings.push(diagnostic.clone());
                record.diagnostic = Some(diagnostic);
            }
        }
        bytes += record.bytes();
        ensure!(
            bytes <= SNAPSHOT_BYTES_MAX,
            "Saved content exceeds 64 MiB; select a project before refreshing."
        );
    }
    Ok((notes, warnings))
}

fn read_note(path: &std::path::Path) -> Result<String> {
    let mut source = String::new();
    std::fs::File::open(path)?
        .take(FILE_BYTES_MAX + 1)
        .read_to_string(&mut source)?;
    ensure!(source.len() as u64 <= FILE_BYTES_MAX, "note exceeds 4 MiB");
    let mut lines = source.split_inclusive('\n');
    let first = lines.next().unwrap_or_default();
    if first.trim_start_matches('\u{feff}').trim() != "---" {
        return Ok(source);
    }
    let mut offset = first.len();
    for line in lines {
        offset += line.len();
        if line.trim() == "---" {
            return Ok(source[offset..].to_string());
        }
    }
    bail!("unclosed Markdown frontmatter")
}

fn expand_home(raw: &str) -> Result<PathBuf> {
    if raw == "~" {
        return std::env::home_dir().context("Cannot resolve the home directory.");
    }
    if let Some(path) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return Ok(std::env::home_dir()
            .context("Cannot resolve the home directory.")?
            .join(path));
    }
    Ok(PathBuf::from(raw))
}

pub(super) fn task_status(raw: i32) -> Result<TaskStatus> {
    Ok(match pb::TaskStatus::try_from(raw)? {
        pb::TaskStatus::Active => TaskStatus::Active,
        pb::TaskStatus::Done => TaskStatus::Done,
        pb::TaskStatus::Cancelled => TaskStatus::Cancelled,
        pb::TaskStatus::Backlog => TaskStatus::Backlog,
        pb::TaskStatus::Unspecified => bail!("The server returned an unspecified task status."),
    })
}

fn task_record(task: pb::ListedTask, datetime_format: &DateTimeFormat) -> Result<Record> {
    let id = TaskId::try_new(task.id)?;
    let mut record = Record::new(
        RecordId::Task(id.clone()),
        id.project_id().clone(),
        task.heading,
        task.file_path.into(),
    );
    record.status = Some(task_status(task.status)?);
    record.blocked = task.blocked;
    record.set_body(task.body);
    let format_timestamp = |raw: String| {
        raw.parse::<TaskTimestamp>()
            .ok()
            .and_then(|timestamp| datetime_format.format(timestamp).ok())
            .unwrap_or(raw)
    };
    let mut metadata = Vec::new();
    if let Some(claim) = task.claim {
        let label = match claim.box_name {
            Some(box_name) => format!("{}@{box_name}", claim.agent),
            None => claim.agent,
        };
        metadata.push((
            "running".to_string(),
            format!("{label} since {}", format_timestamp(claim.claimed_at)),
        ));
        record.running = Some(label);
    }
    for (label, value) in [
        ("group", task.group),
        ("tags", task.raw_tags),
        ("created", task.created_at.map(format_timestamp)),
        ("completed", task.completed_at.map(format_timestamp)),
        ("commits", task.commits),
    ] {
        if let Some(value) = value {
            metadata.push((label.to_string(), value));
        }
    }
    if let Some(priority) = task.priority {
        record.priority = Some(
            pb::PriorityTier::try_from(priority)
                .context("invalid priority")?
                .as_str_name()
                .trim_start_matches("PRIORITY_TIER_")
                .to_lowercase()
                .parse()?,
        );
    }
    if let Some(effort) = task.effort {
        record.effort = Some(
            pb::EffortTier::try_from(effort)
                .context("invalid effort")?
                .as_str_name()
                .trim_start_matches("EFFORT_TIER_")
                .to_lowercase()
                .parse()?,
        );
    }
    if !task.blocked_by.is_empty() {
        metadata.push(("blocked by".into(), task.blocked_by.join(", ")));
    }
    record.blocked_by = task
        .blocked_by
        .iter()
        .filter_map(|id| id.parse().ok())
        .collect();
    if let Some(choice) = task.fold_choice {
        let choice = match pb::TaskFoldChoice::try_from(choice) {
            Ok(pb::TaskFoldChoice::Followup) => "followup",
            Ok(pb::TaskFoldChoice::Independent) => "independent",
            Ok(pb::TaskFoldChoice::Unspecified) | Err(_) => {
                bail!("The server returned an invalid fold choice.")
            }
        };
        metadata.push(("fold".into(), choice.into()));
    }
    record.metadata = metadata;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str) -> pb::ListedTask {
        pb::ListedTask {
            id: id.into(),
            heading: format!("{id} title"),
            status: pb::TaskStatus::Active as i32,
            ..Default::default()
        }
    }

    fn task_row(id: &str, dependents: Vec<pb::TaskListTaskRow>) -> pb::TaskListTaskRow {
        pb::TaskListTaskRow {
            task: Some(listed(id)),
            dependent_count: dependents.len() as u64,
            dependents,
        }
    }

    fn rows_of(rows: Vec<pb::TaskListRow>) -> Result<TaskRows> {
        let mut listing = TaskRows {
            records: Vec::new(),
            tree: ListTreeBuilder::default(),
            hidden: 0,
            bytes: 0,
        };
        for row in rows {
            listing.add_row(row, 0, &mut |task| {
                task_record(task, &DateTimeFormat::default())
            })?;
        }
        Ok(listing)
    }

    #[test]
    fn tree_listings_load_every_task_once_with_folded_rows_and_representatives() {
        use crate::browser::ListRowKind;

        let blocker = task_row("FOO-0012", vec![task_row("FOO-0013", Vec::new())]);
        let group = pb::TaskListGroupRow {
            path: "release_prep".into(),
            member_count: 3,
            representative: Some(listed("FOO-0014")),
            members: [blocker, task_row("FOO-0014", Vec::new())]
                .map(|row| pb::TaskListRow {
                    row: Some(pb::task_list_row::Row::Task(row)),
                })
                .into(),
        };
        let listing = rows_of(vec![
            pb::TaskListRow {
                row: Some(pb::task_list_row::Row::Group(group.clone())),
            },
            pb::TaskListRow {
                row: Some(pb::task_list_row::Row::Task(task_row(
                    "FOO-0001",
                    Vec::new(),
                ))),
            },
        ])
        .unwrap();
        let ids = listing
            .records
            .iter()
            .map(|record| record.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["FOO-0012", "FOO-0013", "FOO-0014", "FOO-0001"]);
        let tree = listing.tree.finish();
        assert_eq!(
            tree.row(0).kind,
            ListRowKind::Group {
                path: "release_prep".into(),
                representative: 2
            }
        );
        assert_eq!(tree.row(0).folded_count, 3);
        assert_eq!(
            tree.rows().iter().map(|row| row.depth).collect::<Vec<_>>(),
            [0, 1, 2, 1, 0]
        );

        let mut orphaned = group;
        orphaned.representative = Some(listed("FOO-0099"));
        let error = rows_of(vec![pb::TaskListRow {
            row: Some(pb::task_list_row::Row::Group(orphaned)),
        }])
        .err()
        .unwrap();
        assert!(error.to_string().contains("representative"), "{error}");

        let mut nested = task_row("FOO-0100", Vec::new());
        for number in 101..=170 {
            nested = task_row(&format!("FOO-{number:04}"), vec![nested]);
        }
        let error = rows_of(vec![pb::TaskListRow {
            row: Some(pb::task_list_row::Row::Task(nested)),
        }])
        .err()
        .unwrap();
        assert!(error.to_string().contains("levels deep"), "{error}");
    }

    #[test]
    fn project_inference_uses_directory_boundaries_and_the_deepest_root() {
        let root = tempfile::tempdir().unwrap();
        for path in [
            "source/child/src",
            "source-other",
            "tasks/child",
            "tasks-other",
        ] {
            std::fs::create_dir_all(root.path().join(path)).unwrap();
        }
        let project = |id: &str, tasks: &str, source: &str| pb::Project {
            id: id.into(),
            tasks_path: root.path().join(tasks).to_str().unwrap().into(),
            source_kind: Some("directory".into()),
            source_value: Some(root.path().join(source).to_str().unwrap().into()),
            ..Default::default()
        };
        let projects = [
            project("ROOT", "tasks", "source"),
            project("LEAF", "tasks/child", "source/child"),
        ];
        for (directory, expected) in [
            ("source", Some("ROOT")),
            ("source/child/src", Some("LEAF")),
            ("tasks/child", Some("LEAF")),
            ("source-other", None),
            ("tasks-other", None),
        ] {
            assert_eq!(
                infer_project(&projects, &root.path().join(directory))
                    .unwrap()
                    .map(|id| id.to_string())
                    .as_deref(),
                expected,
            );
        }
        #[cfg(unix)]
        {
            let alias = root.path().join("linked-source");
            std::os::unix::fs::symlink(root.path().join("source/child"), &alias).unwrap();
            assert_eq!(
                infer_project(&projects, &alias.join("src"))
                    .unwrap()
                    .unwrap()
                    .as_ref(),
                "LEAF",
            );
        }
    }

    #[test]
    fn note_previews_exclude_frontmatter_and_report_read_errors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("PWF-NOTE-0001.md");
        std::fs::write(
            &path,
            "\u{feff}---\r\nid: PWF-NOTE-0001\r\n---\r\n# Note\r\nbody",
        )
        .unwrap();
        assert_eq!(read_note(&path).unwrap(), "# Note\r\nbody");
        std::fs::write(&path, "---\nid: broken").unwrap();
        assert!(read_note(&path).is_err());
    }
}
