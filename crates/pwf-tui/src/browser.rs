mod list_tree;

use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
};

use aho_corasick::AhoCorasick;
use pwf_models::{
    note::NoteId,
    project::{ProjectId, ProjectIdSet},
    settings::{RgbColor, TaskStatusColors},
    task::{EffortTier, PriorityTier, TaskId, TaskStatus},
};
use ratatui_textarea::TextArea;

pub(super) use self::list_tree::{ListRow, ListRowKind, ListTree, ListTreeBuilder};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum RecordId {
    Task(TaskId),
    Note(NoteId),
}

impl RecordId {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Task(id) => id.as_ref(),
            Self::Note(id) => id.as_ref(),
        }
    }

    pub fn task(&self) -> Option<&TaskId> {
        match self {
            Self::Task(id) => Some(id),
            Self::Note(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Project {
    pub id: ProjectId,
    pub title: String,
    pub tasks_path: PathBuf,
}

#[derive(Clone, Debug)]
pub(super) enum ProjectScope {
    All,
    Project(ProjectId),
    /// The box's default project scope from its client configuration.
    Projects(ProjectIdSet),
    /// Resolves to the project whose directories contain this path, else the default scope.
    Directory(PathBuf),
}

impl ProjectScope {
    pub fn project(&self) -> Option<&ProjectId> {
        match self {
            Self::Project(id) => Some(id),
            Self::All | Self::Projects(_) | Self::Directory(_) => None,
        }
    }

    pub fn includes(&self, project: &ProjectId) -> bool {
        match self {
            Self::All | Self::Directory(_) => true,
            Self::Project(id) => id == project,
            Self::Projects(scope) => scope.contains(project),
        }
    }
}

impl From<Option<ProjectId>> for ProjectScope {
    fn from(project: Option<ProjectId>) -> Self {
        project.map_or(Self::All, Self::Project)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Record {
    pub id: RecordId,
    pub project: ProjectId,
    pub title: String,
    pub status: Option<TaskStatus>,
    pub priority: Option<PriorityTier>,
    pub effort: Option<EffortTier>,
    pub verified: bool,
    body: String,
    pub path: PathBuf,
    pub metadata: Vec<(String, String)>,
    pub diagnostic: Option<String>,
    /// The agent executing this task right now, such as `claude@desktop`.
    pub running: Option<String>,
    pub running_color: RgbColor,
    /// A direct blocker is still unresolved.
    pub blocked: bool,
    /// The task's direct blockers, resolved or not.
    pub blocked_by: Vec<TaskId>,
    id_folded: String,
    body_unicode_folds_to_ascii: bool,
}

impl Record {
    pub fn set_body(&mut self, body: String) {
        self.body = body;
        self.body_unicode_folds_to_ascii = !self.body.is_ascii()
            && self.body.chars().any(|character| {
                !character.is_ascii() && character.to_lowercase().any(|folded| folded.is_ascii())
            });
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn new(id: RecordId, project: ProjectId, title: String, path: PathBuf) -> Self {
        let id_folded = id.as_str().to_ascii_lowercase();
        Self {
            id,
            project,
            title,
            status: None,
            priority: None,
            effort: None,
            verified: false,
            body: String::new(),
            path,
            metadata: Vec::new(),
            diagnostic: None,
            running: None,
            running_color: TaskStatusColors::default().running(),
            blocked: false,
            blocked_by: Vec::new(),
            id_folded,
            body_unicode_folds_to_ascii: false,
        }
    }

    pub fn bytes(&self) -> usize {
        self.body.len() + self.id_folded.len() + self.title.len()
    }

    pub fn status_label(&self) -> &'static str {
        match self.status {
            Some(TaskStatus::Active) => "active",
            Some(TaskStatus::Backlog) => "backlog",
            Some(TaskStatus::Done) => "done",
            Some(TaskStatus::Cancelled) => "cancelled",
            None if self.verified => "verified note",
            None => "note",
        }
    }
}

struct IdQuery {
    folded: String,
    task_id: Option<TaskId>,
}

impl IdQuery {
    fn new(query: &str) -> Self {
        Self {
            folded: query.trim().to_lowercase(),
            task_id: query.parse::<TaskId>().ok(),
        }
    }

    fn matches(&self, record: &Record) -> bool {
        let mut candidate = record.id_folded.bytes();
        (self.task_id.is_none() || record.id.task().is_some())
            && self
                .folded
                .bytes()
                .all(|character| candidate.any(|next| next == character))
    }
}

struct ContentQuery {
    text: String,
    sensitive: bool,
    matcher: Option<AhoCorasick>,
}

impl ContentQuery {
    fn new(query: &str) -> Self {
        let sensitive = query.chars().any(char::is_uppercase);
        let text = if sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let matcher = (!sensitive)
            .then(|| {
                AhoCorasick::builder()
                    .ascii_case_insensitive(true)
                    .build([&text])
                    .ok()
            })
            .flatten();
        Self {
            text,
            sensitive,
            matcher,
        }
    }

    fn matches(&self, text: &str, unicode_folds_to_ascii: bool) -> bool {
        if self.sensitive {
            return text.contains(&self.text);
        }
        if let Some(matcher) = &self.matcher {
            if matcher.is_match(text) {
                return true;
            }
            if self.text.is_ascii() && !unicode_folds_to_ascii {
                return false;
            }
        }
        text.to_lowercase().contains(&self.text)
    }

    fn first_match_line(&self, text: &str, unicode_folds_to_ascii: bool) -> Option<usize> {
        if self.text.contains(['\r', '\n']) {
            return text
                .lines()
                .position(|line| self.matches(line, unicode_folds_to_ascii));
        }
        let folded;
        let (text, offset) = if self.sensitive {
            (text, text.find(&self.text))
        } else if self.text.is_ascii()
            && !unicode_folds_to_ascii
            && let Some(matcher) = &self.matcher
        {
            (text, matcher.find(text).map(|matched| matched.start()))
        } else {
            folded = text.to_lowercase();
            let offset = folded.find(&self.text);
            (folded.as_str(), offset)
        };
        offset.map(|offset| text[..offset].matches('\n').count())
    }
}

#[derive(Clone, Copy)]
enum ContentMatch {
    Unchecked,
    Missing,
    Line(usize),
}

pub(super) struct Snapshot {
    /// The resolved scope; never `Directory`.
    pub scope: ProjectScope,
    pub projects: Vec<Project>,
    pub records: Vec<Record>,
    pub tree: ListTree,
    pub tasks_hidden: u64,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StatusFilter {
    #[default]
    Active,
    Backlog,
    Done,
    Cancelled,
    All,
}

impl StatusFilter {
    pub fn next(self) -> Self {
        match self {
            Self::Active => Self::Backlog,
            Self::Backlog => Self::Done,
            Self::Done => Self::Cancelled,
            Self::Cancelled => Self::All,
            Self::All => Self::Active,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Backlog => "backlog",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::All => "all statuses",
        }
    }

    fn accepts(self, status: Option<TaskStatus>) -> bool {
        status.is_none_or(|status| match self {
            Self::Active => status == TaskStatus::Active,
            Self::Backlog => status == TaskStatus::Backlog,
            Self::Done => status == TaskStatus::Done,
            Self::Cancelled => status == TaskStatus::Cancelled,
            Self::All => true,
        })
    }
}

impl From<TaskStatus> for StatusFilter {
    fn from(status: TaskStatus) -> Self {
        match status {
            TaskStatus::Active => Self::Active,
            TaskStatus::Backlog => Self::Backlog,
            TaskStatus::Done => Self::Done,
            TaskStatus::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum KindFilter {
    #[default]
    All,
    Tasks,
    Notes,
}

impl KindFilter {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Tasks,
            Self::Tasks => Self::Notes,
            Self::Notes => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "tasks + notes",
            Self::Tasks => "tasks",
            Self::Notes => "notes",
        }
    }

    fn accepts(self, id: &RecordId) -> bool {
        match self {
            Self::All => true,
            Self::Tasks => id.task().is_some(),
            Self::Notes => id.task().is_none(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SearchMode {
    #[default]
    Ids,
    Contents,
}

/// Identifies a list row across reloads.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    Record(RecordId),
    Group { project: ProjectId, path: String },
}

pub(super) struct Browser {
    pub projects: Vec<Project>,
    pub records: Vec<Record>,
    /// The list rows over `records`, with groups and blocker folds.
    pub tree: ListTree,
    /// Changes whenever `records` is replaced, so derived views can tell reloads apart.
    pub records_generation: u64,
    pub tasks_hidden: u64,
    pub project_scope: ProjectScope,
    pub status: StatusFilter,
    pub kind: KindFilter,
    pub search_mode: SearchMode,
    pub query: TextArea<'static>,
    pub searching: bool,
    /// Listed rows of `tree`, in display order.
    pub visible: Vec<usize>,
    /// Records that pass the filters and search, folded or not.
    pub records_matched: usize,
    pub selected: usize,
    /// The first Markdown body row shown below the preview heading.
    pub preview_scroll: usize,
    /// A body source line to scroll to once the preview is laid out, such as a content match.
    pub preview_anchor_line: Option<usize>,
    /// The last useful scroll position, measured by the latest drawn preview.
    pub preview_scroll_max: usize,
    pub references: BTreeSet<TaskId>,
    /// Folded rows the user expanded; kept across reloads.
    expanded: HashSet<RowKey>,
    /// Whether a search lists every row holding a match expanded, ignoring `expanded`.
    revealing: bool,
    /// Per record: whether it passes the filters and search.
    record_shown: Vec<bool>,
    content_query: Option<ContentQuery>,
    content_matches: Vec<ContentMatch>,
}

impl Browser {
    pub fn new(project_scope: ProjectScope) -> Self {
        Self {
            projects: Vec::new(),
            records: Vec::new(),
            tree: ListTree::default(),
            records_generation: 0,
            tasks_hidden: 0,
            project_scope,
            status: StatusFilter::default(),
            kind: KindFilter::default(),
            search_mode: SearchMode::default(),
            query: TextArea::default(),
            searching: false,
            visible: Vec::new(),
            records_matched: 0,
            selected: 0,
            preview_scroll: 0,
            preview_anchor_line: None,
            preview_scroll_max: 0,
            references: BTreeSet::new(),
            expanded: HashSet::new(),
            revealing: false,
            record_shown: Vec::new(),
            content_query: None,
            content_matches: Vec::new(),
        }
    }

    pub fn replace(&mut self, snapshot: Snapshot) {
        let selected = self.current_row().map(|row| self.row_key(row));
        self.project_scope = snapshot.scope;
        self.projects = snapshot.projects;
        self.records = snapshot.records;
        self.tree = snapshot.tree;
        self.records_generation = self.records_generation.wrapping_add(1);
        self.tasks_hidden = snapshot.tasks_hidden;
        self.refilter();
        if let Some(key) = selected
            && let Some(position) = self
                .visible
                .iter()
                .position(|row| self.row_key(*row) == key)
        {
            self.selected = position;
            self.reset_preview();
        }
    }

    pub fn refilter(&mut self) {
        let query = self.query.lines().join("\n");
        let id_query = (self.search_mode == SearchMode::Ids).then(|| IdQuery::new(&query));
        self.content_query = (self.search_mode == SearchMode::Contents && !query.is_empty())
            .then(|| ContentQuery::new(&query));
        self.content_matches.clear();
        self.content_matches
            .resize(self.records.len(), ContentMatch::Unchecked);
        self.record_shown = self
            .records
            .iter()
            .map(|record| {
                self.project_scope.includes(&record.project)
                    && self.status.accepts(record.status)
                    && self.kind.accepts(&record.id)
                    && match &id_query {
                        Some(id_query) => id_query.matches(record),
                        None => self.content_query.as_ref().is_none_or(|query| {
                            query.matches(&record.body, record.body_unicode_folds_to_ascii)
                        }),
                    }
            })
            .collect();
        self.records_matched = self.record_shown.iter().filter(|shown| **shown).count();
        self.revealing = self.content_query.is_some()
            || id_query
                .as_ref()
                .is_some_and(|query| !query.folded.is_empty());
        let visible = self
            .tree
            .visible(&self.record_shown, self.revealing, |row| {
                self.expanded.contains(&self.row_key(row))
            });
        self.visible = match id_query.as_ref().and_then(|query| query.task_id.as_ref()) {
            // Top-level rows holding the exact task come first.
            Some(id) => {
                let mut blocks = visible
                    .chunk_by(|_, next| self.tree.row(*next).depth > 0)
                    .collect::<Vec<_>>();
                blocks.sort_by_key(|block| {
                    !block
                        .iter()
                        .any(|row| self.records[self.tree.row(*row).record()].id.task() == Some(id))
                });
                blocks.concat()
            }
            None => visible,
        };
        self.selected = self.selected.min(self.visible.len().saturating_sub(1));
        self.reset_preview();
    }

    /// Refilters for a changed query and selects its best match: the exact task, else the
    /// first matching record rather than a row that only holds matches.
    pub fn query_changed(&mut self) {
        self.selected = 0;
        self.refilter();
        let exact = (self.search_mode == SearchMode::Ids)
            .then(|| self.query.lines().join("\n").parse::<TaskId>().ok())
            .flatten();
        let matching = |row: &usize| match self.tree.row(*row).kind {
            ListRowKind::Record(record) => self.record_shown[record],
            ListRowKind::Group { .. } => false,
        };
        let best = exact
            .and_then(|id| {
                self.visible.iter().position(|row| {
                    matching(row)
                        && self.records[self.tree.row(*row).record()].id.task() == Some(&id)
                })
            })
            .or_else(|| self.visible.iter().position(matching));
        if let Some(best) = best {
            self.selected = best;
            self.reset_preview();
        }
    }

    /// Clears the search and keeps the selected row listed, expanding the rows it is nested in.
    pub fn clear_query(&mut self) {
        let selected = self.current_row();
        self.query = TextArea::default();
        match selected {
            Some(row) => self.reveal_row(row),
            None => self.refilter(),
        }
    }

    /// The listed row under the selection.
    pub fn current_row(&self) -> Option<usize> {
        self.visible.get(self.selected).copied()
    }

    /// The record a row shows: a group's representative.
    pub fn row_record(&self, row: usize) -> &Record {
        &self.records[self.tree.row(row).record()]
    }

    pub fn current(&self) -> Option<&Record> {
        self.current_row().map(|row| self.row_record(row))
    }

    /// Whether the listed row at `position` shows its members below it.
    pub fn row_open(&self, position: usize) -> bool {
        match (self.visible.get(position), self.visible.get(position + 1)) {
            (Some(row), Some(next)) => self.tree.contains(*row, *next),
            _ => false,
        }
    }

    /// Expands the selected folded row; returns whether the list changed.
    pub fn expand_selected(&mut self) -> bool {
        let Some(row) = self.current_row() else {
            return false;
        };
        if self.revealing || !self.tree.has_members(row) || self.row_open(self.selected) {
            return false;
        }
        self.expanded.insert(self.row_key(row));
        self.refilter_keeping(row);
        true
    }

    /// Collapses the selected row, or selects the row it is nested in; returns whether either
    /// happened.
    pub fn collapse_selected(&mut self) -> bool {
        let Some(row) = self.current_row() else {
            return false;
        };
        if !self.revealing && self.row_open(self.selected) {
            self.expanded.remove(&self.row_key(row));
            self.refilter_keeping(row);
            return true;
        }
        let Some(position) = self
            .tree
            .parent(row)
            .and_then(|parent| self.visible.iter().position(|row| *row == parent))
        else {
            return false;
        };
        self.selected = position;
        self.reset_preview();
        true
    }

    fn row_key(&self, row: usize) -> RowKey {
        match &self.tree.row(row).kind {
            ListRowKind::Record(record) => RowKey::Record(self.records[*record].id.clone()),
            ListRowKind::Group {
                path,
                representative,
            } => RowKey::Group {
                project: self.records[*representative].project.clone(),
                path: path.clone(),
            },
        }
    }

    fn refilter_keeping(&mut self, row: usize) {
        self.refilter();
        if let Some(position) = self.visible.iter().position(|listed| *listed == row) {
            self.selected = position;
            self.reset_preview();
        }
    }

    /// Expands every row `row` is nested in, then selects it if the filters list it.
    fn reveal_row(&mut self, row: usize) {
        let mut parent = self.tree.parent(row);
        while let Some(ancestor) = parent {
            self.expanded.insert(self.row_key(ancestor));
            parent = self.tree.parent(ancestor);
        }
        self.refilter_keeping(row);
    }

    pub fn content_match_line(&mut self, index: usize) -> Option<usize> {
        let query = self.content_query.as_ref()?;
        if matches!(self.content_matches[index], ContentMatch::Unchecked) {
            let record = &self.records[index];
            self.content_matches[index] = query
                .first_match_line(&record.body, record.body_unicode_folds_to_ascii)
                .map_or(ContentMatch::Missing, ContentMatch::Line);
        }
        match self.content_matches[index] {
            ContentMatch::Line(line) => Some(line),
            ContentMatch::Missing | ContentMatch::Unchecked => None,
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.visible.len().saturating_sub(1));
        self.reset_preview();
    }

    /// Selects a loaded row, such as a clicked one.
    pub fn select_row(&mut self, row: usize) {
        if let Some(selected) = self.visible.iter().position(|listed| *listed == row) {
            self.selected = selected;
            self.reset_preview();
        }
    }

    /// Selects a record's own row, expanding the rows it is nested in.
    pub fn select_record(&mut self, id: &RecordId) {
        if let Some(row) = (0..self.tree.rows().len()).find(|row| {
            matches!(self.tree.row(*row).kind, ListRowKind::Record(record) if &self.records[record].id == id)
        }) {
            self.reveal_row(row);
        }
    }

    fn reset_preview(&mut self) {
        self.preview_scroll = 0;
        self.preview_anchor_line = self
            .current_row()
            .map(|row| self.tree.row(row).record())
            .and_then(|index| self.content_match_line(index));
    }

    pub fn scroll_preview(&mut self, delta: isize) {
        self.preview_scroll = self
            .preview_scroll
            .saturating_add_signed(delta)
            .min(self.preview_scroll_max);
    }

    /// Whether rows may carry a second line with their matched content.
    pub fn content_search_active(&self) -> bool {
        self.content_query.is_some()
    }

    pub fn toggle_reference(&mut self) {
        let Some(id) = self.current().and_then(|record| record.id.task()).cloned() else {
            return;
        };
        if !self.references.remove(&id) {
            self.references.insert(id);
        }
    }

    pub fn reference_text(&self) -> Option<String> {
        let ids = if self.references.is_empty() {
            vec![self.current()?.id.task()?]
        } else {
            self.references.iter().collect()
        };
        Some(
            ids.iter()
                .map(|id| format!("[[{id}]]"))
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{folded_snapshot, snapshot};

    #[test]
    fn id_search_prioritizes_compact_tasks_and_excludes_record_text() {
        let mut browser = Browser::new(ProjectScope::All);
        for raw in ["ALP-0012", "ALP-0021", "ALP-0001", "BET-0009"] {
            let id: TaskId = raw.parse().unwrap();
            let mut record = Record::new(
                RecordId::Task(id.clone()),
                id.project_id().clone(),
                "alp1 title-only-needle".into(),
                PathBuf::from(format!("/tasks/{id}.md")),
            );
            record.status = Some(TaskStatus::Active);
            record.set_body("alp1 body-only-needle".into());
            browser.records.push(record);
        }
        let note = Record::new(
            RecordId::Note(NoteId::try_new("ALP-NOTE-0001").unwrap()),
            "ALP".parse().unwrap(),
            "alp1 note title".into(),
            "/tasks/ALP-NOTE-0001.md".into(),
        );
        browser.records.push(note);
        browser.tree = ListTree::flat(browser.records.len());

        for query in ["alp1", "AlP1", "alp-1", "alp0001", "ALP-0001", " alp1 "] {
            browser.query = TextArea::from([query]);
            browser.refilter();
            assert_eq!(
                browser.current().unwrap().id.as_str(),
                "ALP-0001",
                "{query}"
            );
            assert!(browser.visible.iter().all(|index| {
                let record = &browser.records[*index];
                record.project.as_ref() == "ALP" && record.id.task().is_some()
            }));
        }
        browser.query = TextArea::from(["alp1"]);
        browser.refilter();
        assert_eq!(browser.visible, [2, 0, 1]);
        for query in ["title-only-needle", "body-only-needle"] {
            browser.query = TextArea::from([query]);
            browser.refilter();
            assert_eq!(browser.visible, Vec::<usize>::new());
        }
        browser.query = TextArea::from(["12"]);
        browser.refilter();
        assert_eq!(browser.current().unwrap().id.as_str(), "ALP-0012");
        browser.kind = KindFilter::Notes;
        browser.query = TextArea::from(["alp-note"]);
        browser.refilter();
        assert_eq!(browser.current().unwrap().id.as_str(), "ALP-NOTE-0001");
    }

    #[test]
    fn contents_search_and_status_filter_keep_notes_visible() {
        let mut browser = Browser::new(ProjectScope::All);
        browser.replace(snapshot());
        browser.search_mode = SearchMode::Contents;
        browser.query.insert_str("saved markdown");
        browser.refilter();
        assert_eq!(browser.visible.len(), 2);
        browser.status = StatusFilter::Done;
        browser.refilter();
        assert_eq!(browser.current().unwrap().title, "Keyboard notes");
        browser.query = TextArea::from(["saved MARKDOWN"]);
        browser.refilter();
        assert_eq!(browser.visible, Vec::<usize>::new());
    }

    #[test]
    fn contents_search_preserves_unicode_lowercasing_and_smart_case() {
        let bodies = [
            "An ASCII Needle\nnext line",
            "İstanbul and \u{212a}elvin\r\nAÇÃO",
            "İ",
            "\u{212a}",
            "İ first\nistanbul later",
            "\u{212a}elvin first\nkelvin later",
            "AÇÃO first\nação later",
            "ΟΣ",
            "ΟΣΑ",
            "ΟΣ ΟΣΑ οσ ος\nΣ",
            "conteúdo útil\nUppercase Title",
            "first\r\nneedle\r\nlast\r",
        ];
        let queries = [
            "needle",
            "Needle",
            "NEEDLE",
            "i",
            "i\u{307}",
            "istanbul",
            "kelvin",
            "ação",
            "AÇÃO",
            "οσ",
            "ος",
            "σ",
            "conteúdo",
            "CONTEÚDO",
            "absent",
            "needle\nnext",
            "needle\r",
        ];
        for body in bodies {
            let mut saved = snapshot();
            saved.records.truncate(1);
            saved.tree = ListTree::flat(1);
            saved.records[0].set_body(body.into());
            let mut browser = Browser::new(ProjectScope::All);
            browser.replace(saved);
            browser.search_mode = SearchMode::Contents;
            for query in queries {
                browser.query = TextArea::from(query.split('\n'));
                browser.refilter();
                let matches = |text: &str| contents_match_reference(text, query);
                assert_eq!(
                    !browser.visible.is_empty(),
                    matches(body),
                    "{body:?} / {query:?}"
                );
                assert_eq!(
                    browser.content_match_line(0),
                    body.lines().position(matches),
                    "snippet {body:?} / {query:?}"
                );
            }
        }
    }

    fn contents_match_reference(text: &str, query: &str) -> bool {
        if query.chars().any(char::is_uppercase) {
            text.contains(query)
        } else {
            text.to_lowercase().contains(&query.to_lowercase())
        }
    }

    #[test]
    fn contents_snippets_follow_query_changes_and_refreshed_bodies() {
        let mut browser = Browser::new(ProjectScope::All);
        let mut saved = snapshot();
        saved.records[0].set_body("first needle\nsecond marker".into());
        browser.replace(saved);
        browser.search_mode = SearchMode::Contents;
        for (query, line) in [("needle", 0), ("marker", 1)] {
            browser.query = TextArea::from([query]);
            browser.refilter();
            assert_eq!(browser.content_match_line(0), Some(line));
            browser.move_selection(0);
            assert_eq!(browser.preview_anchor_line, Some(line));
        }
        let mut saved = snapshot();
        saved.records[0].set_body("changed first line\nchanged second line\nmarker".into());
        browser.replace(saved);
        assert_eq!(browser.content_match_line(0), Some(2));
        assert_eq!(browser.preview_anchor_line, Some(2));
        browser.search_mode = SearchMode::Ids;
        browser.refilter();
        assert_eq!(browser.content_match_line(0), None);
    }

    fn listed(browser: &Browser) -> Vec<&str> {
        browser
            .visible
            .iter()
            .map(|row| match &browser.tree.row(*row).kind {
                ListRowKind::Group { path, .. } => path.as_str(),
                ListRowKind::Record(record) => browser.records[*record].id.as_str(),
            })
            .collect()
    }

    #[test]
    fn folded_rows_expand_collapse_and_return_to_their_parent() {
        let mut browser = Browser::new(ProjectScope::All);
        browser.replace(folded_snapshot());
        assert_eq!(listed(&browser), ["release_prep", "FOO-0003", "FOO-0005"]);
        assert_eq!(browser.records_matched, 5);
        assert_eq!(browser.current().unwrap().id.as_str(), "FOO-0012");
        assert!(browser.expand_selected());
        assert!(!browser.expand_selected());
        assert_eq!(
            listed(&browser),
            [
                "release_prep",
                "FOO-0012",
                "FOO-0013",
                "FOO-0003",
                "FOO-0005"
            ]
        );
        assert!(browser.row_open(0) && !browser.row_open(1));
        browser.move_selection(2);
        assert!(!browser.expand_selected());
        assert!(browser.collapse_selected());
        assert_eq!(browser.selected, 0);
        browser.move_selection(3);
        assert!(browser.expand_selected());
        browser.replace(folded_snapshot());
        assert_eq!(listed(&browser).len(), 6);
        assert_eq!(browser.current().unwrap().id.as_str(), "FOO-0003");
        assert!(browser.collapse_selected());
        assert_eq!(listed(&browser).len(), 5);
        browser.move_selection(-1);
        assert!(browser.collapse_selected());
        assert_eq!(browser.selected, 0);
        assert!(browser.collapse_selected());
        assert_eq!(listed(&browser), ["release_prep", "FOO-0003", "FOO-0005"]);
        assert!(!browser.collapse_selected());
    }

    #[test]
    fn searches_expand_to_matching_members_and_clearing_keeps_them_listed() {
        let mut browser = Browser::new(ProjectScope::All);
        browser.replace(folded_snapshot());
        browser.move_selection(2);
        browser.query = TextArea::from(["foo13"]);
        browser.query_changed();
        assert_eq!(listed(&browser), ["release_prep", "FOO-0013"]);
        assert_eq!(browser.records_matched, 1);
        assert_eq!(browser.current().unwrap().id.as_str(), "FOO-0013");
        assert!(!browser.expand_selected());
        assert!(browser.collapse_selected());
        assert_eq!(browser.selected, 0);
        browser.move_selection(1);
        browser.clear_query();
        assert_eq!(
            listed(&browser),
            [
                "release_prep",
                "FOO-0012",
                "FOO-0013",
                "FOO-0003",
                "FOO-0005"
            ]
        );
        assert_eq!(browser.current().unwrap().id.as_str(), "FOO-0013");

        browser.query = TextArea::from(["foo5"]);
        browser.query_changed();
        assert_eq!(listed(&browser)[0], "FOO-0005");
        browser.search_mode = SearchMode::Contents;
        browser.query = TextArea::from(["parser"]);
        browser.query_changed();
        assert_eq!(listed(&browser), ["FOO-0003", "FOO-0004"]);
        assert_eq!(browser.current().unwrap().id.as_str(), "FOO-0004");
        browser.search_mode = SearchMode::Ids;
        browser.query = TextArea::default();
        browser.refilter();
        browser.select_record(&RecordId::Task("foo4".parse().unwrap()));
        assert_eq!(browser.current().unwrap().id.as_str(), "FOO-0004");
        assert!(listed(&browser).contains(&"FOO-0004"));
    }

    #[test]
    fn reference_selection_survives_filters_and_refresh() {
        let mut browser = Browser::new(ProjectScope::All);
        browser.replace(snapshot());
        browser.toggle_reference();
        browser.kind = KindFilter::Notes;
        browser.refilter();
        browser.toggle_reference();
        browser.replace(snapshot());
        assert_eq!(browser.reference_text().as_deref(), Some("[[PWF-0007]]"));
        browser.references.clear();
        assert!(browser.reference_text().is_none());
    }
}
