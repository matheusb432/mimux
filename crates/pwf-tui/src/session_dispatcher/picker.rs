//! The dispatcher's state: the listed tasks, the search, the highlight, the marks, and the plan
//! of what Enter would start. Keys and clicks change it and say when the dispatcher ends.

use std::{ops::Range, path::PathBuf};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use pwf_models::{
    session::{SessionTaskIds, SessionTaskIdsError},
    task::TaskId,
};
use ratatui::layout::{Position, Rect};
use ratatui_textarea::TextArea;

use crate::{
    backend::OpenTasks,
    browser::{ProjectScope, Record},
    text_input,
};

const QUERY_BYTES_MAX: usize = 256;

/// How the dispatcher ends.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PickerExit {
    Dispatch(SessionTaskIds),
    Leave,
}

pub(crate) enum Listing {
    Loading,
    Failed(String),
    Loaded {
        scope: ProjectScope,
        /// Tasks beyond the listing's cap.
        hidden: u64,
    },
}

/// A warning of the planned session, which never stops it from starting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlanWarning {
    /// A selected task's direct blocker that is not done, or a reference that cannot be read.
    Blocker {
        id: String,
        /// Its status, or why it is no blocker or cannot be read.
        state: String,
        title: Option<String>,
    },
    MalformedBlockers {
        path: String,
        reason: String,
    },
    /// Another agent runs a selected task; the new one takes its claim over.
    Claimed {
        task_id: String,
        claimant: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlanOutcome {
    Pending,
    Ready(Vec<PlanWarning>),
    Failed(String),
}

/// The plan of the tasks Enter would start.
pub(crate) struct Plan {
    pub task_ids: SessionTaskIds,
    pub outcome: PlanOutcome,
}

pub(crate) struct Notice {
    pub text: String,
    pub alert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MouseTarget {
    /// A list row, by its position among the matches.
    Row(usize),
    Key(KeyCode),
}

pub(crate) struct Picker {
    pub(crate) listing: Listing,
    tasks: Vec<Record>,
    query: TextArea<'static>,
    /// Indices into `tasks` of those the search matches, in list order.
    matches: Vec<usize>,
    /// Position of the highlighted task in `matches`.
    highlight: usize,
    marks: Option<SessionTaskIds>,
    pub(crate) notice: Option<Notice>,
    pub(crate) plan: Option<Plan>,
    /// The options of the command Enter runs, quoted for a shell, after the task IDs.
    command_line_options: String,
    pub(crate) home_directory: Option<PathBuf>,
    /// The first list row shown, which the view keeps around the highlight.
    pub(crate) list_scroll: usize,
    pub(crate) mouse_targets: Vec<(Rect, MouseTarget)>,
}

impl Picker {
    pub(crate) fn new(command_line_options: String, home_directory: Option<PathBuf>) -> Self {
        Self {
            listing: Listing::Loading,
            tasks: Vec::new(),
            query: TextArea::default(),
            matches: Vec::new(),
            highlight: 0,
            marks: None,
            notice: None,
            plan: None,
            command_line_options,
            home_directory,
            list_scroll: 0,
            mouse_targets: Vec::new(),
        }
    }

    pub(crate) fn loaded(&mut self, result: Result<OpenTasks, String>) {
        match result {
            Ok(OpenTasks {
                scope,
                records,
                hidden,
            }) => {
                self.tasks = records;
                self.listing = Listing::Loaded { scope, hidden };
                self.refilter();
            }
            Err(error) => self.listing = Listing::Failed(error),
        }
    }

    pub(crate) fn query(&self) -> &str {
        self.query.lines().first().map_or("", String::as_str)
    }

    /// The search text before the cursor, which the view places the terminal cursor after.
    pub(crate) fn query_before_cursor(&self) -> &str {
        let column = self.query.cursor().1;
        let query = self.query();
        query
            .char_indices()
            .nth(column)
            .map_or(query, |(offset, _)| &query[..offset])
    }

    pub(crate) fn task_count(&self) -> usize {
        self.tasks.len()
    }

    /// The tasks the search matches, in list order.
    pub(crate) fn matches(&self) -> impl ExactSizeIterator<Item = &Record> {
        self.matches.iter().map(|&index| &self.tasks[index])
    }

    pub(crate) fn highlight(&self) -> usize {
        self.highlight
    }

    pub(crate) fn highlighted(&self) -> Option<&Record> {
        self.matches
            .get(self.highlight)
            .map(|&index| &self.tasks[index])
    }

    pub(crate) fn marks(&self) -> Option<&SessionTaskIds> {
        self.marks.as_ref()
    }

    pub(crate) fn is_marked(&self, record: &Record) -> bool {
        record.id.task().is_some_and(|id| {
            self.marks
                .as_ref()
                .is_some_and(|marks| marks.iter().any(|marked| marked == id))
        })
    }

    /// What Enter starts: the marked tasks in the order they were marked, or else the
    /// highlighted one.
    pub(crate) fn selection(&self) -> Option<SessionTaskIds> {
        if let Some(marks) = &self.marks {
            return Some(marks.clone());
        }
        let id = self.highlighted()?.id.task()?.clone();
        SessionTaskIds::try_new([id]).ok()
    }

    /// The `pwf session` command line Enter runs.
    pub(crate) fn command_line(&self) -> Option<String> {
        let task_ids = self
            .selection()?
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        Some(format!(
            "pwf session {task_ids} {}",
            self.command_line_options
        ))
    }

    /// The selected tasks that `blocker` blocks.
    pub(crate) fn blocked_selection(&self, blocker: &str) -> Vec<&TaskId> {
        let Some(selection) = self.plan.as_ref().map(|plan| &plan.task_ids) else {
            return Vec::new();
        };
        selection
            .iter()
            .filter(|id| {
                self.tasks.iter().any(|record| {
                    record.id.task() == Some(*id)
                        && record
                            .blocked_by
                            .iter()
                            .any(|blocked_by| blocked_by.as_ref() == blocker)
                })
            })
            .collect()
    }

    /// Where the search matches the title, as byte ranges of the title.
    pub(crate) fn title_matches(&self, title: &str) -> Vec<Range<usize>> {
        if !title.is_ascii() {
            return Vec::new();
        }
        let folded = title.to_ascii_lowercase();
        Query::new(self.query())
            .words
            .iter()
            .filter_map(|word| {
                folded
                    .find(word.as_str())
                    .map(|start| start..start + word.len())
            })
            .collect()
    }

    /// Starts planning a selection that changed since the last plan, returning it.
    pub(crate) fn plan_wanted(&mut self) -> Option<SessionTaskIds> {
        let selection = self.selection();
        if self.plan.as_ref().map(|plan| &plan.task_ids) == selection.as_ref() {
            return None;
        }
        self.plan = selection.clone().map(|task_ids| Plan {
            task_ids,
            outcome: PlanOutcome::Pending,
        });
        selection
    }

    /// Keeps a plan only while its tasks are still the selection.
    pub(crate) fn planned(&mut self, task_ids: &SessionTaskIds, outcome: PlanOutcome) {
        if let Some(plan) = &mut self.plan
            && plan.task_ids == *task_ids
        {
            plan.outcome = outcome;
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<PickerExit> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        self.notice = None;
        match key.code {
            KeyCode::Esc => Some(PickerExit::Leave),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(PickerExit::Leave)
            }
            KeyCode::Enter => self.dispatch(),
            KeyCode::Tab => {
                self.toggle_mark();
                None
            }
            KeyCode::Up => {
                self.highlight = self.highlight.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                self.move_down();
                None
            }
            KeyCode::PageUp => {
                self.highlight = 0;
                None
            }
            KeyCode::PageDown => {
                self.highlight = self.matches.len().saturating_sub(1);
                None
            }
            _ => {
                if text_input::input_key(&mut self.query, key, false, QUERY_BYTES_MAX) {
                    self.refilter();
                }
                None
            }
        }
    }

    pub(crate) fn paste(&mut self, text: &str) {
        text_input::paste(&mut self.query, text, false, QUERY_BYTES_MAX);
        self.refilter();
    }

    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent) -> Option<PickerExit> {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let position = Position::new(mouse.column, mouse.row);
                let target = self
                    .mouse_targets
                    .iter()
                    .find(|(area, _)| area.contains(position))
                    .map(|(_, target)| *target)?;
                match target {
                    MouseTarget::Row(row) => {
                        self.notice = None;
                        self.highlight = row.min(self.matches.len().saturating_sub(1));
                        None
                    }
                    MouseTarget::Key(code) => {
                        self.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
                    }
                }
            }
            MouseEventKind::ScrollUp => {
                self.highlight = self.highlight.saturating_sub(1);
                None
            }
            MouseEventKind::ScrollDown => {
                self.move_down();
                None
            }
            _ => None,
        }
    }

    fn move_down(&mut self) {
        self.highlight = (self.highlight + 1).min(self.matches.len().saturating_sub(1));
    }

    fn dispatch(&mut self) -> Option<PickerExit> {
        let selection = self.selection();
        if selection.is_none() {
            self.notice = Some(Notice {
                text: "No task to start.".into(),
                alert: true,
            });
        }
        selection.map(PickerExit::Dispatch)
    }

    /// Marks or unmarks the highlighted task, then moves down to the next one.
    fn toggle_mark(&mut self) {
        let Some(id) = self
            .highlighted()
            .and_then(|record| record.id.task())
            .cloned()
        else {
            return;
        };
        let mut task_ids = self
            .marks
            .iter()
            .flat_map(SessionTaskIds::iter)
            .cloned()
            .collect::<Vec<_>>();
        match task_ids.iter().position(|marked| *marked == id) {
            Some(position) => {
                task_ids.remove(position);
            }
            None => task_ids.push(id),
        }
        if task_ids.is_empty() {
            self.marks = None;
        } else {
            match SessionTaskIds::try_new(task_ids) {
                Ok(marks) => self.marks = Some(marks),
                Err(error) => {
                    self.notice = Some(Notice {
                        text: mark_refusal(&error),
                        alert: true,
                    });
                    return;
                }
            }
        }
        self.move_down();
    }

    /// Lists the tasks the search matches, the exact task first, and highlights the first.
    fn refilter(&mut self) {
        let query = Query::new(self.query());
        self.matches = (0..self.tasks.len())
            .filter(|&index| query.matches(&self.tasks[index]))
            .collect();
        if let Some(exact) = &query.exact {
            self.matches
                .sort_by_key(|&index| self.tasks[index].id.task() != Some(exact));
        }
        self.highlight = 0;
        self.list_scroll = 0;
    }
}

fn mark_refusal(error: &SessionTaskIdsError) -> String {
    match error {
        SessionTaskIdsError::TooMany { max, .. } => {
            format!("A session takes at most {max} tasks.")
        }
        SessionTaskIdsError::MixedProjects {
            id,
            expected,
            actual,
        } => format!(
            "Marks stay within one project: the marked tasks are {expected}'s, and {id} is {actual}'s."
        ),
        error => error.to_string(),
    }
}

/// Search text: words the title must hold, or part of a task ID such as `nova266`,
/// `NOVA-0266`, or `nova-266`.
struct Query {
    words: Vec<String>,
    /// The text as part of a compact ID, such as `nova266` for `NOVA-0266`.
    compact_id: Option<String>,
    exact: Option<TaskId>,
}

impl Query {
    fn new(text: &str) -> Self {
        Self {
            words: text.split_whitespace().map(str::to_lowercase).collect(),
            compact_id: compact_id(text),
            exact: text.trim().parse().ok(),
        }
    }

    fn matches(&self, record: &Record) -> bool {
        if self.words.is_empty() {
            return true;
        }
        if let Some(compact) = &self.compact_id
            && record
                .id
                .task()
                .is_some_and(|id| id.compact().contains(compact.as_str()))
        {
            return true;
        }
        let title = record.title.to_lowercase();
        self.words.iter().all(|word| title.contains(word.as_str()))
    }
}

/// Letters then digits, ignoring case, hyphens, and the number's leading zeros.
fn compact_id(text: &str) -> Option<String> {
    let folded = text
        .trim()
        .chars()
        .filter(|character| *character != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    let digits_start = folded
        .find(|character: char| character.is_ascii_digit())
        .unwrap_or(folded.len());
    let (letters, digits) = folded.split_at(digits_start);
    let id_shaped = !folded.is_empty()
        && letters
            .chars()
            .all(|character| character.is_ascii_lowercase())
        && digits.chars().all(|character| character.is_ascii_digit());
    id_shaped.then(|| {
        let number = digits.trim_start_matches('0');
        let number = if number.is_empty() { digits } else { number };
        format!("{letters}{number}")
    })
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use pwf_models::{
        project::ProjectId,
        session::{SESSION_TASKS_MAX, SessionTaskIds},
        task::TaskId,
    };

    use super::{Picker, PickerExit, PlanOutcome};
    use crate::{
        backend::OpenTasks,
        browser::{ProjectScope, Record, RecordId},
    };

    fn task(raw: &str, title: &str) -> Record {
        let id: TaskId = raw.parse().unwrap();
        Record::new(
            RecordId::Task(id.clone()),
            id.project_id().clone(),
            title.into(),
            format!("/tasks/{raw}.md").into(),
        )
    }

    fn picker(records: Vec<Record>) -> Picker {
        let mut picker = Picker::new("-y".into(), None);
        picker.loaded(Ok(OpenTasks {
            scope: ProjectScope::Project(ProjectId::try_new("FOO").unwrap()),
            records,
            hidden: 0,
        }));
        picker
    }

    fn press(picker: &mut Picker, code: KeyCode) -> Option<PickerExit> {
        picker.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn task_ids(raw: &[&str]) -> SessionTaskIds {
        SessionTaskIds::try_new(raw.iter().map(|raw| raw.parse().unwrap())).unwrap()
    }

    fn listed(picker: &Picker) -> Vec<&str> {
        picker.matches().map(|record| record.id.as_str()).collect()
    }

    #[test]
    fn tab_marks_in_order_and_moves_down_and_enter_dispatches_the_marks() {
        let mut picker = picker(vec![
            task("FOO-0003", "third"),
            task("FOO-0002", "second"),
            task("FOO-0001", "first"),
        ]);
        press(&mut picker, KeyCode::Tab);
        assert_eq!(picker.highlighted().unwrap().id.as_str(), "FOO-0002");
        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Tab);
        press(&mut picker, KeyCode::PageUp);
        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Tab);
        press(&mut picker, KeyCode::Up);
        press(&mut picker, KeyCode::Tab);
        assert_eq!(
            picker.command_line().as_deref(),
            Some("pwf session FOO-0003,FOO-0001 -y")
        );
        assert_eq!(
            press(&mut picker, KeyCode::Enter),
            Some(PickerExit::Dispatch(task_ids(&["FOO-0003", "FOO-0001"])))
        );
    }

    #[test]
    fn without_marks_enter_dispatches_the_highlighted_task_and_esc_leaves() {
        let mut picker = picker(vec![task("FOO-0002", "second"), task("FOO-0001", "first")]);
        press(&mut picker, KeyCode::PageDown);
        assert_eq!(
            press(&mut picker, KeyCode::Enter),
            Some(PickerExit::Dispatch(task_ids(&["FOO-0001"])))
        );
        assert_eq!(press(&mut picker, KeyCode::Esc), Some(PickerExit::Leave));

        let mut empty = super::Picker::new("-y".into(), None);
        assert_eq!(press(&mut empty, KeyCode::Enter), None);
        assert!(empty.notice.is_some());
    }

    #[test]
    fn marks_stay_within_one_project_and_the_session_limit() {
        let mut records = (1..=SESSION_TASKS_MAX + 1)
            .map(|number| task(&format!("FOO-{number:04}"), "foo task"))
            .collect::<Vec<_>>();
        records.insert(1, task("BAR-0001", "bar task"));
        let mut picker = picker(records);
        press(&mut picker, KeyCode::Tab);
        assert_eq!(picker.highlighted().unwrap().id.as_str(), "BAR-0001");
        press(&mut picker, KeyCode::Tab);
        let refusal = picker.notice.take().unwrap().text;
        assert!(refusal.contains("one project"), "{refusal}");
        assert_eq!(picker.highlighted().unwrap().id.as_str(), "BAR-0001");
        press(&mut picker, KeyCode::Down);
        for _ in 1..SESSION_TASKS_MAX {
            press(&mut picker, KeyCode::Tab);
        }
        assert_eq!(picker.marks().unwrap().iter().len(), SESSION_TASKS_MAX);
        press(&mut picker, KeyCode::Tab);
        let refusal = picker.notice.take().unwrap().text;
        assert!(
            refusal.contains(&format!("at most {SESSION_TASKS_MAX}")),
            "{refusal}"
        );
        assert_eq!(picker.marks().unwrap().iter().len(), SESSION_TASKS_MAX);
    }

    #[test]
    fn search_finds_compact_ids_and_title_words_with_the_exact_task_first() {
        let mut picker = picker(vec![
            task("FOO-0266", "parse the config"),
            task("FOO-0026", "render rows"),
            task("FOO-0001", "config rows"),
        ]);
        for (query, expected) in [
            ("foo26", vec!["FOO-0026", "FOO-0266"]),
            ("FOO-0266", vec!["FOO-0266"]),
            ("foo-266", vec!["FOO-0266"]),
            ("Config", vec!["FOO-0266", "FOO-0001"]),
            ("rows config", vec!["FOO-0001"]),
            ("nothing", vec![]),
        ] {
            picker.query = ratatui_textarea::TextArea::default();
            picker.paste(query);
            assert_eq!(listed(&picker), expected, "{query}");
        }
        picker.query = ratatui_textarea::TextArea::default();
        picker.paste("rows");
        assert_eq!(picker.title_matches("config rows"), vec![7..11]);
    }

    #[test]
    fn a_plan_counts_only_while_its_tasks_are_still_what_enter_starts() {
        let mut picker = picker(vec![task("FOO-0002", "second"), task("FOO-0001", "first")]);
        assert_eq!(picker.plan_wanted(), Some(task_ids(&["FOO-0002"])));
        assert_eq!(picker.plan_wanted(), None);
        press(&mut picker, KeyCode::Down);
        assert_eq!(picker.plan_wanted(), Some(task_ids(&["FOO-0001"])));
        picker.planned(&task_ids(&["FOO-0002"]), PlanOutcome::Ready(Vec::new()));
        assert_eq!(picker.plan.as_ref().unwrap().outcome, PlanOutcome::Pending);
        picker.planned(&task_ids(&["FOO-0001"]), PlanOutcome::Ready(Vec::new()));
        assert_eq!(
            picker.plan.as_ref().unwrap().outcome,
            PlanOutcome::Ready(Vec::new())
        );
    }
}
