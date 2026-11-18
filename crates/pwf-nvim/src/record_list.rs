//! Prepares record summaries and saved Markdown body lines for the Neovim picker.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, BufRead as _, BufReader, Read as _},
    path::{Path, PathBuf},
    time::Instant,
};

use gray_matter::engine::{Engine as _, YAML};
use pwf_client::{PwfClient, pb};
use pwf_models::{
    note::NoteId,
    settings::task_group_color,
    task::{TaskId, TaskListLimit},
};
use rmpv::Value;
use serde::{Deserialize, Deserializer};

use crate::{
    OperationError, REQUEST_TIMEOUT, note_list, project_scope,
    task_list::{self, StatusScope, TaskEntry, TaskNode, clean_text},
};

const FRONTMATTER_BYTES_MAX: usize = 1024 * 1024;
const BODY_BYTES_MAX: usize = 4 * 1024 * 1024;
const PICKER_BYTES_MAX: usize = 64 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListRecordsParams {
    #[serde(default)]
    context_paths: Option<Vec<PathBuf>>,
    status: StatusScope,
    #[serde(deserialize_with = "deserialize_limit")]
    limit: TaskListLimit,
}

fn deserialize_limit<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<TaskListLimit, D::Error> {
    let limit = TaskListLimit::try_new(usize::deserialize(deserializer)?)
        .map_err(serde::de::Error::custom)?;
    TaskListLimit::try_new(limit.get().min(50)).map_err(serde::de::Error::custom)
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RecordListError {
    #[error("cannot read picker record {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot resolve record directory {0:?}")]
    Directory(String),
    #[error("preparing picker records exceeded {} seconds", REQUEST_TIMEOUT.as_secs())]
    TimedOut,
    #[error("picker data exceeds 64 MiB; narrow the project scope or record limit")]
    TooLarge,
}

pub(crate) struct RecordListing {
    project: Option<String>,
    names: Vec<String>,
    contents: Vec<String>,
    files: BTreeMap<String, String>,
    /// Rows behind each folded row, keyed by that row's hidden ID.
    folds: BTreeMap<String, Fold>,
    hidden: u64,
}

/// The members a folded row opens in a nested picker.
struct Fold {
    /// The record that previews the folded row.
    preview: String,
    label: String,
    rows: Vec<String>,
}

impl From<Fold> for Value {
    fn from(fold: Fold) -> Self {
        Value::Map(vec![
            (Value::from("preview"), Value::from(fold.preview)),
            (Value::from("label"), Value::from(fold.label)),
            (
                Value::from("rows"),
                Value::Array(fold.rows.into_iter().map(Value::from).collect()),
            ),
        ])
    }
}

impl From<RecordListing> for Value {
    fn from(listing: RecordListing) -> Self {
        let mut fields = vec![
            (
                Value::from("names"),
                Value::Array(listing.names.into_iter().map(Value::from).collect()),
            ),
            (
                Value::from("contents"),
                Value::Array(listing.contents.into_iter().map(Value::from).collect()),
            ),
            (
                Value::from("files"),
                Value::Map(
                    listing
                        .files
                        .into_iter()
                        .map(|(id, path)| (Value::from(id), Value::from(path)))
                        .collect(),
                ),
            ),
            (
                Value::from("folds"),
                Value::Map(
                    listing
                        .folds
                        .into_iter()
                        .map(|(key, fold)| (Value::from(key), Value::from(fold)))
                        .collect(),
                ),
            ),
            (Value::from("hidden"), Value::from(listing.hidden)),
        ];
        if let Some(project) = listing.project {
            fields.push((Value::from("project"), Value::from(project)));
        }
        Value::Map(fields)
    }
}

pub(crate) async fn execute(
    client: &PwfClient,
    params: ListRecordsParams,
) -> Result<RecordListing, OperationError> {
    let mut projects = project_scope::active_projects(&client.project()).await?;
    let project = params
        .context_paths
        .as_ref()
        .and_then(|paths| project_scope::infer_from_projects(&projects, paths));
    projects.retain(|candidate| project.as_ref().is_none_or(|id| *id == candidate.id));
    let (tasks, notes) = tokio::try_join!(
        task_list::execute(client, project.clone(), params.status, params.limit),
        note_list::execute(client, &projects, params.limit.get()),
    )?;
    let hidden = tasks.hidden + notes.hidden;
    Ok(tokio::task::spawn_blocking(move || {
        collect(project, projects, &tasks.rows, &notes.entries, hidden)
    })
    .await??)
}

struct Record {
    path: String,
    body: String,
    body_line_start: usize,
}

struct RecordSource {
    id: String,
    path: PathBuf,
}

fn collect(
    selected: Option<String>,
    projects: Vec<pb::Project>,
    tasks: &[TaskNode],
    notes: &HashMap<String, String>,
    hidden: u64,
) -> Result<RecordListing, RecordListError> {
    let started = Instant::now();
    let home = std::env::home_dir();
    let mut sources = tasks
        .iter()
        .flat_map(TaskNode::entries)
        .map(|entry| RecordSource {
            id: entry.id.clone(),
            path: entry.path.clone(),
        })
        .collect::<Vec<_>>();
    for project in projects {
        let directory = project_scope::expand_home(&project.tasks_path, home.as_deref())
            .ok_or_else(|| RecordListError::Directory(project.tasks_path.clone()))?;
        for id in notes.keys() {
            if NoteId::try_new(id).is_ok_and(|id| id.project_id().as_ref() == project.id) {
                sources.push(RecordSource {
                    id: id.clone(),
                    path: directory.join(format!("{id}.md")),
                });
            }
        }
    }
    let mut records = BTreeMap::new();
    let mut bytes = 0;
    for RecordSource { id, path } in sources {
        if started.elapsed() >= REQUEST_TIMEOUT {
            return Err(RecordListError::TimedOut);
        }
        let record = match read_record(&id, &path) {
            Ok(record) => record,
            Err(RecordListError::Read { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        bytes += record.path.len() + record.body.len();
        if bytes > PICKER_BYTES_MAX {
            return Err(RecordListError::TooLarge);
        }
        records.insert(id, record);
    }
    let mut listing = RecordListing {
        project: selected,
        names: Vec::new(),
        contents: Vec::new(),
        files: BTreeMap::new(),
        folds: BTreeMap::new(),
        hidden,
    };
    bytes = 0;
    let mut rows = PickerRows {
        records: &records,
        folds: &mut listing.folds,
        bytes: &mut bytes,
    };
    listing.names = rows.rows(tasks)?;
    let mut notes = notes.iter().collect::<Vec<_>>();
    notes.sort();
    for (id, summary) in notes {
        if records.contains_key(id) {
            push_entry(
                &mut listing.names,
                format!("{id}\t1\t{id}\t{}", clean_text(summary)),
                &mut bytes,
            )?;
        }
    }
    for (id, record) in records {
        if started.elapsed() >= REQUEST_TIMEOUT {
            return Err(RecordListError::TimedOut);
        }
        listing.files.insert(id.clone(), record.path);
        for (offset, text) in record.body.lines().enumerate() {
            if text.trim().is_empty() {
                continue;
            }
            let line = record.body_line_start + offset;
            push_entry(
                &mut listing.contents,
                format!("{id}\t{line}\t{id}:{line} {}", clean_text(text)),
                &mut bytes,
            )?;
        }
    }
    Ok(listing)
}

/// Builds picker rows: one per task, or one folded row per group or blocker whose members open
/// in a nested picker. Hidden field 1 is the task ID, `fold:ID`, or `group:PROJECT:PATH`; the
/// visible fields are the leading ID, the text, and a folded row's faint member IDs, so typing a
/// member's ID finds its row.
struct PickerRows<'a> {
    records: &'a BTreeMap<String, Record>,
    folds: &'a mut BTreeMap<String, Fold>,
    bytes: &'a mut usize,
}

impl PickerRows<'_> {
    fn row(&mut self, node: &TaskNode) -> Result<Option<String>, RecordListError> {
        match node {
            TaskNode::Task {
                entry, dependents, ..
            } if dependents.is_empty() => Ok(self.leaf(entry)),
            TaskNode::Task {
                entry,
                dependent_count,
                dependents,
            } => {
                let key = format!("fold:{}", entry.id);
                let mut rows = Vec::new();
                if let Some(row) = self.leaf(entry) {
                    push_entry(&mut rows, row, self.bytes)?;
                }
                rows.extend(self.rows(dependents)?);
                self.folds.insert(
                    key.clone(),
                    Fold {
                        preview: entry.id.clone(),
                        label: format!("{} with blocked tasks", entry.id),
                        rows,
                    },
                );
                Ok(Some(format!(
                    "{key}\t1\t{}\t⏵ {} (+{dependent_count} blocked)\t{}",
                    entry.lead,
                    entry.text,
                    member_ids(node, &entry.id)
                )))
            }
            TaskNode::Group {
                project,
                path,
                member_count,
                representative,
                members,
            } => {
                let key = format!("group:{project}:{path}");
                let rows = self.rows(members)?;
                self.folds.insert(
                    key.clone(),
                    Fold {
                        preview: representative.clone(),
                        label: clean_text(path),
                        rows,
                    },
                );
                let entries = node.entries();
                let Some(lead) = entries.iter().find(|entry| entry.id == *representative) else {
                    return Ok(None);
                };
                let color = task_group_color(path);
                let (red, green, blue) = (color.red(), color.green(), color.blue());
                let paint = format!("\x1b[38;2;{red};{green};{blue}m");
                Ok(Some(format!(
                    "{key}\t1\t{}\t{paint}⏵\x1b[39m {paint}\x1b[1m{}\x1b[22;39m ({member_count}) {}\t{}",
                    lead.lead,
                    clean_text(path),
                    lead.text,
                    member_ids(node, representative)
                )))
            }
        }
    }

    /// One row per node, in identifier order.
    fn rows(&mut self, nodes: &[TaskNode]) -> Result<Vec<String>, RecordListError> {
        let mut rows = Vec::new();
        for node in by_lead(nodes.iter()) {
            let Some(row) = self.row(node)? else {
                continue;
            };
            push_entry(&mut rows, row, self.bytes)?;
        }
        Ok(rows)
    }

    /// A task's own row; tasks whose files vanished while listing have none.
    fn leaf(&self, entry: &TaskEntry) -> Option<String> {
        self.records
            .contains_key(&entry.id)
            .then(|| format!("{}\t1\t{}\t{}", entry.id, entry.lead, entry.text))
    }
}

/// Rows in the picker's identifier order.
fn by_lead<'a>(nodes: impl Iterator<Item = &'a TaskNode>) -> Vec<&'a TaskNode> {
    let mut nodes = nodes.collect::<Vec<_>>();
    nodes.sort_by(|left, right| left.lead().cmp(right.lead()));
    nodes
}

/// The faint IDs of a folded row's tasks other than the one it leads with.
fn member_ids(node: &TaskNode, lead: &str) -> String {
    let ids = node
        .entries()
        .into_iter()
        .map(|entry| entry.id.as_str())
        .filter(|id| *id != lead)
        .collect::<Vec<_>>()
        .join(" ");
    format!("\x1b[2m{ids}\x1b[22m")
}

fn push_entry(
    entries: &mut Vec<String>,
    entry: String,
    bytes: &mut usize,
) -> Result<(), RecordListError> {
    *bytes += entry.len();
    if *bytes > PICKER_BYTES_MAX {
        return Err(RecordListError::TooLarge);
    }
    entries.push(entry);
    Ok(())
}

fn read_record(id: &str, path: &Path) -> Result<Record, RecordListError> {
    let read_error = |source| RecordListError::Read {
        path: path.to_path_buf(),
        source,
    };
    let mut reader = BufReader::new(fs::File::open(path).map_err(read_error)?);
    let (metadata, body_line_start, mut body) =
        read_frontmatter(&mut reader).map_err(read_error)?;
    if TaskId::try_new(id).is_ok()
        && (metadata.id.as_deref() != Some(id) || metadata.kind.as_deref() == Some("note"))
    {
        return Err(read_error(io::Error::new(
            io::ErrorKind::InvalidData,
            "task identity changed while preparing picker records",
        )));
    }
    reader
        .take(BODY_BYTES_MAX as u64 + 1)
        .read_to_string(&mut body)
        .map_err(read_error)?;
    if body.len() > BODY_BYTES_MAX {
        return Err(read_error(io::Error::new(
            io::ErrorKind::InvalidData,
            "record body exceeds 4 MiB",
        )));
    }
    let path = path
        .to_str()
        .ok_or_else(|| RecordListError::Directory(path.display().to_string()))?
        .to_string();
    Ok(Record {
        path,
        body,
        body_line_start,
    })
}

#[derive(Default, Deserialize)]
struct Metadata {
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

fn read_frontmatter(reader: &mut impl io::BufRead) -> io::Result<(Metadata, usize, String)> {
    let mut reader = reader.take(FRONTMATTER_BYTES_MAX as u64 + 1);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let fence = |line: &str| line.trim_end_matches(['\r', '\n', ' ', '\t']) == "---";
    if !fence(line.strip_prefix('\u{feff}').unwrap_or(&line)) {
        return Ok((Metadata::default(), 1, line));
    }
    let mut yaml = String::new();
    let mut line_number = 1;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unclosed YAML frontmatter",
            ));
        }
        line_number += 1;
        if yaml.len() + line.len() > FRONTMATTER_BYTES_MAX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "YAML frontmatter exceeds 1 MiB",
            ));
        }
        if fence(&line) {
            let metadata = YAML::parse(&yaml)
                .and_then(|value| value.deserialize::<Option<Metadata>>())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
                .unwrap_or_default();
            return Ok((metadata, line_number + 1, String::new()));
        }
        yaml.push_str(&line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_location_preserves_frontmatter_newlines_and_quoted_identity() {
        for newline in ["\n", "\r\n"] {
            let source = format!(
                "\u{feff}---{newline}'id': \"PWF-0007\"{newline}type: task{newline}--- \t{newline}body"
            );
            let mut reader = io::Cursor::new(source.as_bytes());
            let (metadata, line, prefix) = read_frontmatter(&mut reader).unwrap();
            assert_eq!(metadata.id.as_deref(), Some("PWF-0007"));
            assert_eq!(line, 5);
            assert_eq!(prefix, "");
            let mut body = String::new();
            reader.read_to_string(&mut body).unwrap();
            assert_eq!(body, "body");
        }
        let (metadata, line, prefix) =
            read_frontmatter(&mut io::Cursor::new(b"# Note\nbody\n")).unwrap();
        assert!(metadata.id.is_none());
        assert_eq!(line, 1);
        assert_eq!(prefix, "# Note\n");
        assert!(read_frontmatter(&mut io::Cursor::new(b"---\nid: PWF-0007\n")).is_err());
    }

    fn node(id: &str, dependents: Vec<TaskNode>) -> TaskNode {
        TaskNode::Task {
            entry: TaskEntry {
                id: id.into(),
                path: PathBuf::from(format!("/tasks/{id}.md")),
                lead: id.into(),
                text: format!("{id} title"),
            },
            dependent_count: dependents.len() as u64,
            dependents,
        }
    }

    #[test]
    fn folded_rows_match_member_ids_and_open_their_members() {
        let tasks = [
            TaskNode::Group {
                project: "FOO".into(),
                path: "release_prep".into(),
                member_count: 3,
                representative: "FOO-0012".into(),
                members: vec![
                    node("FOO-0014", Vec::new()),
                    node("FOO-0012", vec![node("FOO-0013", Vec::new())]),
                ],
            },
            node("FOO-0001", Vec::new()),
        ];
        let records = ["FOO-0001", "FOO-0012", "FOO-0013", "FOO-0014"]
            .into_iter()
            .map(|id| {
                (
                    id.to_string(),
                    Record {
                        path: format!("/tasks/{id}.md"),
                        body: String::new(),
                        body_line_start: 1,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut folds = BTreeMap::new();
        let mut bytes = 0;
        let mut rows = PickerRows {
            records: &records,
            folds: &mut folds,
            bytes: &mut bytes,
        };
        let names = by_lead(tasks.iter())
            .into_iter()
            .map(|node| rows.row(node).unwrap().unwrap())
            .collect::<Vec<_>>();
        let color = task_group_color("release_prep");
        let release_prep = format!(
            "\x1b[38;2;{};{};{}m",
            color.red(),
            color.green(),
            color.blue()
        );
        assert_eq!(
            names,
            [
                "FOO-0001\t1\tFOO-0001\tFOO-0001 title".to_string(),
                format!(
                    "group:FOO:release_prep\t1\tFOO-0012\t{release_prep}⏵\x1b[39m {release_prep}\x1b[1mrelease_prep\x1b[22;39m (3) FOO-0012 title\t\x1b[2mFOO-0014 FOO-0013\x1b[22m"
                ),
            ]
        );
        assert_eq!(folds["group:FOO:release_prep"].preview, "FOO-0012");
        assert_eq!(
            folds["group:FOO:release_prep"].rows,
            [
                "fold:FOO-0012\t1\tFOO-0012\t⏵ FOO-0012 title (+1 blocked)\t\x1b[2mFOO-0013\x1b[22m",
                "FOO-0014\t1\tFOO-0014\tFOO-0014 title",
            ]
        );
        assert_eq!(
            folds["fold:FOO-0012"].rows,
            [
                "FOO-0012\t1\tFOO-0012\tFOO-0012 title",
                "FOO-0013\t1\tFOO-0013\tFOO-0013 title",
            ]
        );
    }

    #[test]
    fn record_text_cannot_inject_picker_rows_or_fields() {
        assert_eq!(
            clean_text("title\nbody\twith\rcontrols\u{1b}[31m"),
            "title body with controls [31m"
        );
    }
}
