//! The dispatcher's state: the listed tasks, the search, the highlight, the marks, the session
//! choices, and the plan of what Enter would start. Keys and clicks change it and say when the
//! dispatcher ends.

use std::{ops::Range, path::PathBuf};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use pwf_models::{
    session::{SessionTaskIds, SessionTaskIdsError, options::SessionChoices},
    task::TaskId,
};
use ratatui::layout::{Position, Rect};
use ratatui_textarea::TextArea;

use super::{
    SessionDispatch,
    choices::{Choices, TypedChoice},
};
use crate::{
    backend::OpenTasks,
    browser::{ProjectScope, Record},
    text_input,
};

const QUERY_BYTES_MAX: usize = 256;

/// How the dispatcher ends.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PickerExit {
    Dispatch(SessionDispatch),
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

/// The plan of the session Enter would start.
pub(crate) struct Plan {
    pub task_ids: SessionTaskIds,
    pub choices: SessionChoices,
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
    /// A choice in the band, which a click changes as its Alt chord does, and a right click as
    /// Shift with it.
    Choice(ChoiceTarget),
}

/// A choice in the band that a key or a click changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChoiceTarget {
    Agent,
    Model,
    Effort,
    Prompt,
    /// A snippet by its position among the offered ones.
    Snippet(usize),
}

impl ChoiceTarget {
    /// The choice an Alt chord's key changes: `a` the agent, `m` the model, `e` the effort, `p`
    /// the prompt, and a digit from 1 a snippet.
    fn from_key(key: char) -> Option<Self> {
        Some(match key {
            'a' => Self::Agent,
            'm' => Self::Model,
            'e' => Self::Effort,
            'p' => Self::Prompt,
            '1'..='9' => Self::Snippet(usize::from(key as u8 - b'1')),
            _ => return None,
        })
    }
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
    pub(crate) choices: Choices,
    /// Whether Enter plans the session rather than starting it.
    dry_run: bool,
    pub(crate) notice: Option<Notice>,
    pub(crate) plan: Option<Plan>,
    pub(crate) home_directory: Option<PathBuf>,
    /// The first list row shown, which the view keeps around the highlight.
    pub(crate) list_scroll: usize,
    pub(crate) mouse_targets: Vec<(Rect, MouseTarget)>,
}

impl Picker {
    pub(crate) fn new(choices: Choices, dry_run: bool, home_directory: Option<PathBuf>) -> Self {
        Self {
            listing: Listing::Loading,
            tasks: Vec::new(),
            query: TextArea::default(),
            matches: Vec::new(),
            highlight: 0,
            marks: None,
            choices,
            dry_run,
            notice: None,
            plan: None,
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

    /// The tasks of the session Enter starts, in its order.
    pub(crate) fn selection_records(&self) -> Vec<&Record> {
        let Some(selection) = self.selection() else {
            return Vec::new();
        };
        selection
            .iter()
            .filter_map(|id| {
                self.tasks
                    .iter()
                    .find(|record| record.id.task() == Some(id))
            })
            .collect()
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
            self.choices.command_line_flags(self.dry_run)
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

    /// Starts planning a session that changed since the last plan, returning what to plan.
    pub(crate) fn plan_wanted(&mut self) -> Option<SessionDispatch> {
        let wanted = self.selection().map(|task_ids| SessionDispatch {
            task_ids,
            choices: self.choices.current(),
        });
        let planned = self.plan.as_ref().map(|plan| SessionDispatch {
            task_ids: plan.task_ids.clone(),
            choices: plan.choices.clone(),
        });
        if planned == wanted {
            return None;
        }
        self.plan = wanted.clone().map(|wanted| Plan {
            task_ids: wanted.task_ids,
            choices: wanted.choices,
            outcome: PlanOutcome::Pending,
        });
        wanted
    }

    /// Keeps a plan only while it is still of the session Enter would start.
    pub(crate) fn planned(&mut self, planned: &SessionDispatch, outcome: PlanOutcome) {
        if let Some(plan) = &mut self.plan
            && plan.task_ids == planned.task_ids
            && plan.choices == planned.choices
        {
            plan.outcome = outcome;
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<PickerExit> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        self.notice = None;
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(PickerExit::Leave);
        }
        if let KeyCode::Char(character) = key.code
            && key.modifiers.contains(KeyModifiers::ALT)
            && !key.modifiers.contains(KeyModifiers::CONTROL)
        {
            let backward =
                key.modifiers.contains(KeyModifiers::SHIFT) || character.is_ascii_uppercase();
            let character = character.to_ascii_lowercase();
            if character == 'r' {
                self.choices.reset();
            } else if let Some(target) = ChoiceTarget::from_key(character) {
                self.choose(target, backward);
            }
            return None;
        }
        if self.choices.focus().is_some() {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.choices.stop_typing(),
                KeyCode::Tab | KeyCode::BackTab => {}
                _ => {
                    self.choices.type_key(key);
                }
            }
            return None;
        }
        match key.code {
            KeyCode::Esc => Some(PickerExit::Leave),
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
        if self.choices.focus().is_some() {
            self.choices.paste(text);
            return;
        }
        text_input::paste(&mut self.query, text, false, QUERY_BYTES_MAX);
        self.refilter();
    }

    /// Cycles the agent or effort, backward when asked, moves the keys into the model or
    /// prompt field, or turns a snippet on or off.
    fn choose(&mut self, target: ChoiceTarget, backward: bool) {
        match target {
            ChoiceTarget::Agent => self.choices.cycle_agent(!backward),
            ChoiceTarget::Effort => self.choices.cycle_effort(!backward),
            ChoiceTarget::Model => self.choices.start_typing(TypedChoice::Model),
            ChoiceTarget::Prompt => self.choices.start_typing(TypedChoice::Prompt),
            ChoiceTarget::Snippet(position) => {
                if let Err(offered) = self.choices.toggle_snippet(position) {
                    self.notice = Some(Notice {
                        text: format!(
                            "No snippet {}: pwf offers {offered}, `w` first.",
                            position + 1
                        ),
                        alert: true,
                    });
                }
            }
        }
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
                    MouseTarget::Choice(target) => {
                        self.notice = None;
                        self.choose(target, false);
                        None
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                let position = Position::new(mouse.column, mouse.row);
                if let Some(MouseTarget::Choice(target)) = self
                    .mouse_targets
                    .iter()
                    .find(|(area, _)| area.contains(position))
                    .map(|(_, target)| *target)
                {
                    self.notice = None;
                    self.choose(target, true);
                }
                None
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
        let Some(task_ids) = self.selection() else {
            self.notice = Some(Notice {
                text: "No task to start.".into(),
                alert: true,
            });
            return None;
        };
        Some(PickerExit::Dispatch(SessionDispatch {
            task_ids,
            choices: self.choices.current(),
        }))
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
    use std::collections::BTreeMap;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use pwf_models::{
        project::ProjectId,
        session::{
            SESSION_TASKS_MAX, SessionEffort, SessionTaskIds,
            options::{SessionChoices, SessionOptions},
        },
        settings::SessionSettings,
        task::TaskId,
    };

    use super::{Picker, PickerExit, PlanOutcome};
    use crate::{
        backend::OpenTasks,
        browser::{ProjectScope, Record, RecordId},
        session_dispatcher::{
            SessionDispatch,
            choices::{Choices, EarlierValues},
        },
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

    fn bare_picker() -> Picker {
        let options = SessionOptions::new(SessionSettings::default().with_snippets(
            BTreeMap::from([("g".parse().unwrap(), "grill me.".parse().unwrap())]),
        ));
        let choices = Choices::new(options, SessionChoices::default(), EarlierValues::default());
        Picker::new(choices, false, None)
    }

    fn picker(records: Vec<Record>) -> Picker {
        let mut picker = bare_picker();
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

    fn dispatch(raw: &[&str]) -> PickerExit {
        PickerExit::Dispatch(SessionDispatch {
            task_ids: task_ids(raw),
            choices: SessionChoices::default(),
        })
    }

    fn alt(picker: &mut Picker, character: char) -> Option<PickerExit> {
        picker.handle_key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::ALT))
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
            Some(dispatch(&["FOO-0003", "FOO-0001"]))
        );
    }

    #[test]
    fn without_marks_enter_dispatches_the_highlighted_task_and_esc_leaves() {
        let mut picker = picker(vec![task("FOO-0002", "second"), task("FOO-0001", "first")]);
        press(&mut picker, KeyCode::PageDown);
        assert_eq!(
            press(&mut picker, KeyCode::Enter),
            Some(dispatch(&["FOO-0001"]))
        );
        assert_eq!(press(&mut picker, KeyCode::Esc), Some(PickerExit::Leave));

        let mut empty = bare_picker();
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
    fn a_plan_counts_only_while_its_tasks_and_choices_are_still_what_enter_starts() {
        let mut picker = picker(vec![task("FOO-0002", "second"), task("FOO-0001", "first")]);
        let wanted = |picker: &mut Picker| picker.plan_wanted().map(|wanted| wanted.task_ids);
        assert_eq!(wanted(&mut picker), Some(task_ids(&["FOO-0002"])));
        assert_eq!(wanted(&mut picker), None);
        press(&mut picker, KeyCode::Down);
        let first = picker.plan_wanted().unwrap();
        assert_eq!(first.task_ids, task_ids(&["FOO-0001"]));
        alt(&mut picker, 'e');
        let low = picker.plan_wanted().unwrap();
        assert_eq!(low.choices.effort, Some(SessionEffort::Low));
        picker.planned(&first, PlanOutcome::Ready(Vec::new()));
        assert_eq!(picker.plan.as_ref().unwrap().outcome, PlanOutcome::Pending);
        picker.planned(&low, PlanOutcome::Ready(Vec::new()));
        assert_eq!(
            picker.plan.as_ref().unwrap().outcome,
            PlanOutcome::Ready(Vec::new())
        );
    }

    #[test]
    fn alt_chords_change_the_choices_enter_dispatches_and_typing_goes_to_the_focused_field() {
        let mut picker = picker(vec![task("FOO-0002", "second"), task("FOO-0001", "first")]);
        alt(&mut picker, 'a');
        alt(&mut picker, 'e');
        alt(&mut picker, 'E');
        alt(&mut picker, 'E');
        alt(&mut picker, '2');
        alt(&mut picker, 'p');
        picker.paste("fix it");
        press(&mut picker, KeyCode::Char('!'));
        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Esc);
        press(&mut picker, KeyCode::Down);
        assert_eq!(
            picker.command_line().as_deref(),
            Some("pwf session FOO-0001 -a claude -p 'fix it!' -w:g -e max -y")
        );
        alt(&mut picker, '3');
        assert!(picker.notice.take().unwrap().text.contains("pwf offers 2"));
        alt(&mut picker, 'r');
        assert_eq!(
            press(&mut picker, KeyCode::Enter),
            Some(PickerExit::Dispatch(SessionDispatch {
                task_ids: task_ids(&["FOO-0001"]),
                choices: SessionChoices {
                    pushed_prompt: Some("fix it!".parse().unwrap()),
                    ..SessionChoices::default()
                },
            }))
        );
    }

    #[test]
    fn the_band_lists_each_task_enter_starts_with_its_title_even_when_the_search_hides_it() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut picker = picker(vec![
            task("FOO-0001", "first"),
            task("FOO-0002", "second"),
            task("FOO-0003", &"a long title ".repeat(8)),
        ]);
        let band = |picker: &mut Picker, height: u16| {
            let mut terminal = Terminal::new(TestBackend::new(60, height)).unwrap();
            terminal
                .draw(|frame| crate::view::session_dispatcher::render(frame, picker))
                .unwrap();
            (2..5)
                .map(|y| {
                    (0..60)
                        .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                        .collect::<String>()
                        .trim_end()
                        .to_string()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(band(&mut picker, 30)[0], " FOO-0001  first");

        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Tab);
        press(&mut picker, KeyCode::Up);
        press(&mut picker, KeyCode::Up);
        press(&mut picker, KeyCode::Tab);
        for character in "second".chars() {
            press(&mut picker, KeyCode::Char(character));
        }
        press(&mut picker, KeyCode::Tab);

        assert_eq!(listed(&picker), ["FOO-0002"]);
        assert_eq!(
            band(&mut picker, 30),
            [
                " FOO-0003  a long title a long title a long title a long t…".to_string(),
                " FOO-0001  first".to_string(),
                " FOO-0002  second".to_string(),
            ]
        );
        assert_eq!(
            band(&mut picker, 12)[..2],
            [
                " FOO-0003  a long title a long title a long title a long t…".to_string(),
                " +2 more tasks".to_string(),
            ]
        );
    }

    #[test]
    fn choice_chips_wrap_at_a_phone_width_and_a_click_or_right_click_changes_them() {
        use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};

        use super::{ChoiceTarget, MouseTarget};

        let mut picker = picker(vec![task("FOO-0001", "first")]);
        let mut terminal = Terminal::new(TestBackend::new(45, 19)).unwrap();
        let mut draw = |picker: &mut Picker| {
            terminal
                .draw(|frame| crate::view::session_dispatcher::render(frame, picker))
                .unwrap();
        };
        draw(&mut picker);
        let target = |picker: &Picker, wanted: ChoiceTarget| {
            picker
                .mouse_targets
                .iter()
                .find(|(_, target)| *target == MouseTarget::Choice(wanted))
                .map(|(area, _)| *area)
                .unwrap()
        };
        let agent = target(&picker, ChoiceTarget::Agent);
        let effort = target(&picker, ChoiceTarget::Effort);
        let snippet = target(&picker, ChoiceTarget::Snippet(1));
        let prompt = target(&picker, ChoiceTarget::Prompt);
        assert!(prompt.y > agent.y, "{agent:?} {prompt:?}");
        let click = |picker: &mut Picker, area: ratatui::layout::Rect, button: MouseButton| {
            picker.handle_mouse(MouseEvent {
                kind: MouseEventKind::Down(button),
                column: area.x,
                row: area.y,
                modifiers: KeyModifiers::NONE,
            });
        };

        click(&mut picker, agent, MouseButton::Left);
        click(&mut picker, effort, MouseButton::Right);
        click(&mut picker, snippet, MouseButton::Left);
        click(&mut picker, prompt, MouseButton::Left);
        picker.paste("go");
        draw(&mut picker);

        assert_eq!(
            picker.command_line().as_deref(),
            Some("pwf session FOO-0001 -a claude -p go -w:g -e max -y")
        );
        let band = (1..6)
            .map(|y| {
                (0..45)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(band.contains("agent claude "), "{band}");
        assert!(band.contains("model agent config (default)"), "{band}");
    }
}
