use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use pwf_models::{project::ProjectId, revision::ContentRevision, task::TaskId};
use ratatui::{
    layout::{Position, Rect},
    widgets::ListState,
};
use ratatui_textarea::TextArea;

use crate::{
    backend::{Blocker, Outcome, Question, Work},
    browser::{Browser, ProjectScope, RecordId, SearchMode, Snapshot},
    draft::{Draft, DraftKind, FieldKind, TIERS, TaskAction, TierField, parse_blockers},
    feed::FeedEvent,
    group_picker::GroupPicker,
    grouping_review::{GroupingDecision, GroupingReview},
    keymap::{KeyAction, Keymap, Navigation},
    nvim_editor::{NvimInput, NvimScreen},
    text_input,
    view::{PaneArrangement, PreviewBody},
};

const QUERY_BYTES_MAX: usize = 4096;

pub(super) enum Effect {
    Work(Work),
    CancelRead,
    Confirm(bool),
    EditInline { id: RecordId, path: PathBuf },
    EditorInput(NvimInput),
    Copy(String),
    RememberRecordsHidden(bool),
    Quit,
}

#[derive(PartialEq, Eq)]
pub(super) enum NoticeKind {
    Loading,
    Info,
    Error,
}

pub(super) struct Notice {
    pub text: String,
    pub kind: NoticeKind,
    pub details: Option<NoticeDetails>,
}

pub(super) struct NoticeDetails {
    pub scroll: u16,
    pub scroll_max: u16,
}

impl Notice {
    pub fn is_error(&self) -> bool {
        self.kind == NoticeKind::Error
    }
}

#[derive(Clone, Copy)]
pub(super) enum ProjectPurpose {
    Browse,
    NewTask,
    NewNote,
    Grouping,
}

pub(super) struct BlockerPicker {
    pub candidates: Vec<Blocker>,
    search_texts_folded: Vec<String>,
    pub query: TextArea<'static>,
    pub selected: usize,
    pub marked: BTreeSet<TaskId>,
}

impl BlockerPicker {
    pub fn new(candidates: Vec<Blocker>, marked: BTreeSet<TaskId>) -> Self {
        let search_texts_folded = candidates
            .iter()
            .map(|candidate| format!("{} {}", candidate.id, candidate.title).to_lowercase())
            .collect();
        Self {
            candidates,
            search_texts_folded,
            query: TextArea::default(),
            selected: 0,
            marked,
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
        match key.code {
            KeyCode::Enter => {
                return Some(
                    self.marked
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            }
            KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End => {
                let count = self.visible().len();
                move_position(
                    &mut self.selected,
                    count,
                    Navigation::from_fixed_key(key.code),
                );
            }
            KeyCode::Char(' ') => {
                let index = *self.visible().get(self.selected)?;
                let id = self.candidates[index].id.clone();
                if !self.marked.remove(&id) {
                    self.marked.insert(id);
                }
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.marked.clear();
            }
            _ => {
                text_input::input_key(&mut self.query, key, false, QUERY_BYTES_MAX);
                self.selected = 0;
            }
        }
        None
    }

    pub fn visible(&self) -> Vec<usize> {
        let query = self.query.lines().join(" ").to_lowercase();
        self.search_texts_folded
            .iter()
            .enumerate()
            .filter(|(_, text)| text.contains(&query))
            .map(|(index, _)| index)
            .collect()
    }
}

pub(super) enum Dialog {
    Projects {
        purpose: ProjectPurpose,
        selected: usize,
    },
    Actions {
        id: TaskId,
        state: ListState,
        anchor: Option<Position>,
    },
    Blockers(Box<BlockerPicker>),
    Groups(Box<GroupPicker>),
    Grouping(Box<GroupingReview>),
    Help {
        scroll: usize,
    },
    Inspection {
        revision: Option<ContentRevision>,
        current: String,
        scroll: usize,
    },
}

pub(super) enum LocalQuestion {
    DiscardDraft,
    QuitDraft,
    /// Asking the grouping model spends tokens and can take minutes.
    ProposeGrouping(ProjectId),
    ApplyGrouping(GroupingDecision),
}

pub(super) struct ConfirmationView {
    pub question: Question,
    pub affirmative: bool,
    pub local: Option<LocalQuestion>,
    pub scroll: u16,
}

pub(super) struct Pending {
    pub id: u64,
    pub writes: bool,
}

#[derive(Clone)]
pub(super) enum MouseAction {
    ScrollRecords,
    ScrollPreview,
    /// A row of the loaded list tree.
    Row {
        row: usize,
        tap: RowTap,
    },
    /// The compact details header's way back to the list.
    ShowList,
    ActionMenu,
    SelectAction(usize),
    EditTier {
        id: TaskId,
        field: TierField,
    },
    SelectTier(usize),
}

/// What a left click on a list row does besides selecting it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowTap {
    Select,
    /// Shows a compact item's details.
    OpenDetails,
    /// Expands or collapses a compact item from its chevron or group line.
    ToggleFold,
}

/// Whether loaded records follow the server's change stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FeedState {
    Connecting,
    Live,
    /// Records may be outdated until the stream reconnects.
    Stale {
        reason: String,
    },
}

/// The pane the compact arrangement shows; it starts on the list and is not remembered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum CompactPane {
    #[default]
    List,
    Details,
}

/// A task named on the command line, edited inline once its project's records first load.
pub(super) enum StartupEdit {
    Requested(TaskId),
    Located { id: TaskId, path: PathBuf },
}

/// A record's Markdown file open in the embedded Neovim, which receives all input.
pub(super) struct InlineEdit {
    pub id: RecordId,
    pub screen: Arc<Mutex<NvimScreen>>,
}

pub(super) struct App {
    pub browser: Browser,
    pub inline_edit: Option<InlineEdit>,
    /// Where the editor grid appears, measured each frame so the resident editor stays sized.
    pub editor_area: Rect,
    /// The remembered choice for the stacked and side-by-side arrangements.
    pub records_hidden: bool,
    /// The arrangement of the last frame, so keys act on the panes they see.
    pub arrangement: PaneArrangement,
    pub compact_pane: CompactPane,
    /// Shortens preview paths to `~`.
    pub home_directory: Option<PathBuf>,
    /// The current record's reflowed Markdown, reused until its record, body, or width changes.
    pub preview_body: Option<PreviewBody>,
    pub draft: Option<Draft>,
    pub dialog: Option<Dialog>,
    pub confirmation: Option<ConfirmationView>,
    pub pending: Option<Pending>,
    pub notice: Notice,
    pub notice_area: Rect,
    pub tick: usize,
    pub mouse_targets: Vec<(Rect, MouseAction)>,
    /// Footer hints and the key a tap on each sends; kept apart from `mouse_targets`, which
    /// modal surfaces replace.
    pub hint_targets: Vec<(Rect, KeyEvent)>,
    pub feed: FeedState,
    pub startup_edit: Option<StartupEdit>,
    pub keymap: Keymap,
    /// A change arrived while a reload would have interrupted other work.
    reload_requested: bool,
}

impl App {
    pub fn new(project_scope: ProjectScope) -> Self {
        Self {
            browser: Browser::new(project_scope),
            inline_edit: None,
            editor_area: Rect::default(),
            records_hidden: false,
            arrangement: PaneArrangement::SideBySide,
            compact_pane: CompactPane::List,
            home_directory: None,
            preview_body: None,
            draft: None,
            dialog: None,
            confirmation: None,
            pending: None,
            notice: Notice {
                text: "Loading saved tasks and notes…".into(),
                kind: NoticeKind::Loading,
                details: None,
            },
            notice_area: Rect::default(),
            tick: 0,
            mouse_targets: Vec::new(),
            hint_targets: Vec::new(),
            feed: FeedState::Connecting,
            startup_edit: None,
            keymap: Keymap::default(),
            reload_requested: false,
        }
    }

    /// The pane shown while the compact arrangement shows one at a time.
    pub fn compact_pane_shown(&self) -> Option<CompactPane> {
        (self.arrangement == PaneArrangement::Compact).then_some(self.compact_pane)
    }

    /// Reloads records when the change stream goes live or reports changes, deferring the reload
    /// while a read, write, form, dialog, or confirmation is open.
    pub fn feed_event(&mut self, event: FeedEvent) -> Option<Effect> {
        match event {
            FeedEvent::Live => {
                self.feed = FeedState::Live;
                self.request_reload()
            }
            FeedEvent::Changed => self.request_reload(),
            FeedEvent::Disconnected { reason } => {
                self.feed = FeedState::Stale { reason };
                None
            }
        }
    }

    /// Runs a reload that a change requested while the frontend was busy.
    pub fn deferred_reload(&mut self) -> Option<Effect> {
        (self.reload_requested && self.idle()).then(|| {
            self.reload_requested = false;
            self.load()
        })
    }

    /// Records that a load is starting, which satisfies any requested reload.
    pub fn loading_records(&mut self) {
        self.reload_requested = false;
    }

    fn request_reload(&mut self) -> Option<Effect> {
        self.reload_requested = true;
        self.deferred_reload()
    }

    fn idle(&self) -> bool {
        self.pending.is_none()
            && self.draft.is_none()
            && self.dialog.is_none()
            && self.confirmation.is_none()
            && self.notice.details.is_none()
    }

    /// Locates a requested startup task before the first load, so the load shows its status.
    pub fn startup(&self) -> Effect {
        match &self.startup_edit {
            Some(StartupEdit::Requested(id)) => Effect::Work(Work::LocateTask(id.clone())),
            Some(StartupEdit::Located { .. }) | None => self.load(),
        }
    }

    pub fn load(&self) -> Effect {
        Effect::Work(Work::Load {
            scope: self.browser.project_scope.clone(),
            status: self.browser.status,
        })
    }

    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Notice {
            text: text.into(),
            kind: if error {
                NoticeKind::Error
            } else {
                NoticeKind::Info
            },
            details: None,
        };
    }

    fn loading(&mut self) {
        self.notice = Notice {
            text: "Loading saved tasks and notes…".into(),
            kind: NoticeKind::Loading,
            details: None,
        };
    }

    pub fn ask_server(&mut self, question: Question) {
        self.confirmation = Some(ConfirmationView {
            question,
            affirmative: false,
            local: None,
            scroll: 0,
        });
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Effect> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if self.notice.details.is_some() {
            let action = self.keymap.action(key);
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter)
                || matches!(action, Some(KeyAction::Message | KeyAction::Quit))
            {
                self.notice.details = None;
            } else if let Some(KeyAction::Navigate(navigation)) = action {
                self.scroll_notice_details(Some(navigation));
            }
            return None;
        }
        if self.inline_edit.is_some() {
            return Some(Effect::EditorInput(NvimInput::Key(key)));
        }
        self.mouse_targets.clear();
        self.hint_targets.clear();
        if self.confirmation.is_some() {
            return self.handle_confirmation(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return self.quit();
        }
        if self.dialog.is_some() {
            return self.handle_dialog(key);
        }
        if self.draft.is_some() {
            return self.handle_draft(key);
        }
        if self.browser.searching {
            return self.handle_search(key);
        }
        self.handle_browser(key)
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) -> (bool, Option<Effect>) {
        let position = Position::new(mouse.column, mouse.row);
        if self.notice.details.is_some() {
            return (self.handle_notice_details_mouse(mouse.kind), None);
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            if self.notice_area.contains(position) {
                self.open_notice_details();
                return (true, None);
            }
            if let Some(key) = self
                .hint_targets
                .iter()
                .find_map(|(area, key)| area.contains(position).then_some(*key))
            {
                return (true, self.handle_key(key));
            }
        }
        if self.inline_edit.is_some() {
            let area = self.editor_area;
            let effect = area.contains(position).then(|| {
                Effect::EditorInput(NvimInput::Mouse {
                    kind: mouse.kind,
                    modifiers: mouse.modifiers,
                    row: mouse.row - area.y,
                    column: mouse.column - area.x,
                })
            });
            return (false, effect);
        }
        if self.pending.is_some() || self.confirmation.is_some() {
            return (false, None);
        }
        let action = self
            .mouse_targets
            .iter()
            .rev()
            .find_map(|(area, action)| area.contains(position).then(|| action.clone()));
        if self.dialog.is_some() {
            return self.handle_menu_mouse(mouse.kind, action);
        }
        let delta = match mouse.kind {
            MouseEventKind::ScrollUp => -3,
            MouseEventKind::ScrollDown => 3,
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right) => 0,
            _ => return (false, None),
        };
        if delta != 0 {
            if self.draft.is_some() {
                return (false, None);
            }
            let before = (self.browser.selected, self.browser.preview_scroll);
            match action {
                Some(MouseAction::ScrollRecords | MouseAction::Row { .. }) => {
                    self.browser.move_selection(delta);
                }
                Some(MouseAction::ScrollPreview) => self.browser.scroll_preview(delta),
                _ => {}
            }
            return (
                before != (self.browser.selected, self.browser.preview_scroll),
                None,
            );
        }
        if let Some(MouseAction::Row { row, tap }) = action
            && self.draft.is_none()
        {
            self.click_row(row, tap, mouse.kind, position);
            return (true, None);
        }
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return (false, None);
        }
        let effect = match action {
            Some(MouseAction::EditTier { id, field })
                if self.draft.is_none()
                    && self.browser.current().and_then(|record| record.id.task()) == Some(&id) =>
            {
                Some(Effect::Work(Work::Action {
                    id,
                    action: TaskAction::Tier(field),
                }))
            }
            Some(MouseAction::SelectTier(index)) => self.select_tier(index),
            Some(MouseAction::ShowList) => {
                self.compact_pane = CompactPane::List;
                None
            }
            _ => return (false, None),
        };
        self.mouse_targets.clear();
        (true, effect)
    }

    /// Selects the clicked row; a right click opens its task's actions, and a left click opens a
    /// compact item's details or toggles its fold.
    fn click_row(&mut self, row: usize, tap: RowTap, kind: MouseEventKind, position: Position) {
        self.browser.select_row(row);
        self.browser.searching = false;
        self.mouse_targets.clear();
        if kind == MouseEventKind::Down(MouseButton::Right) {
            if let Some(id) = self.browser.current().and_then(|record| record.id.task()) {
                self.dialog = Some(Dialog::Actions {
                    id: id.clone(),
                    state: ListState::default().with_selected(Some(0)),
                    anchor: Some(position),
                });
            }
            return;
        }
        match tap {
            RowTap::Select => {}
            RowTap::OpenDetails => self.compact_pane = CompactPane::Details,
            RowTap::ToggleFold => {
                if !self.browser.expand_selected() && self.browser.row_open(self.browser.selected) {
                    self.browser.collapse_selected();
                }
            }
        }
    }

    fn handle_menu_mouse(
        &mut self,
        kind: MouseEventKind,
        target: Option<MouseAction>,
    ) -> (bool, Option<Effect>) {
        let Some(Dialog::Actions { id, state, .. }) = &mut self.dialog else {
            return (false, None);
        };
        match (kind, target) {
            (MouseEventKind::Down(MouseButton::Left), Some(MouseAction::SelectAction(index))) => {
                let effect = Effect::Work(Work::Action {
                    id: id.clone(),
                    action: TaskAction::ALL[index],
                });
                self.dialog = None;
                self.mouse_targets.clear();
                (true, Some(effect))
            }
            (MouseEventKind::Down(MouseButton::Left | MouseButton::Right), None) => {
                self.dialog = None;
                self.mouse_targets.clear();
                (true, None)
            }
            (MouseEventKind::Moved, Some(MouseAction::SelectAction(index))) => {
                let changed = state.selected() != Some(index);
                state.select(Some(index));
                (changed, None)
            }
            (MouseEventKind::ScrollUp | MouseEventKind::ScrollDown, Some(_)) => {
                let before = state.selected().unwrap_or(0);
                let mut selected = before;
                move_position(
                    &mut selected,
                    TaskAction::ALL.len(),
                    Some(match kind {
                        MouseEventKind::ScrollUp => Navigation::Up,
                        _ => Navigation::Down,
                    }),
                );
                state.select(Some(selected));
                (before != selected, None)
            }
            _ => (false, None),
        }
    }

    fn select_tier(&mut self, index: usize) -> Option<Effect> {
        let draft = self.draft.as_mut()?;
        if !matches!(draft.kind, DraftKind::Tier { .. }) || draft.requires_inspection {
            return None;
        }
        draft.fields[0].set_text(TIERS.get(index)?);
        self.save_draft()
    }

    fn save_draft(&mut self) -> Option<Effect> {
        let draft = self.draft.as_ref()?;
        if matches!(draft.kind, DraftKind::Tier { .. })
            && !draft.dirty()
            && !draft.requires_inspection
        {
            self.draft = None;
            self.notify("Value unchanged.", false);
            return None;
        }
        match self.draft.as_ref()?.mutation() {
            Ok(mutation) => Some(Effect::Work(Work::Submit(mutation))),
            Err(error) => {
                self.notify(error.to_string(), true);
                None
            }
        }
    }

    pub fn paste(&mut self, text: &str) -> Option<Effect> {
        if self.notice.details.is_some() {
            return None;
        }
        if self.inline_edit.is_some() {
            return Some(Effect::EditorInput(NvimInput::Paste(text.to_string())));
        }
        self.mouse_targets.clear();
        if self.pending.is_some()
            || self.confirmation.is_some()
            || self
                .dialog
                .as_ref()
                .is_some_and(|dialog| !matches!(dialog, Dialog::Blockers(_) | Dialog::Groups(_)))
        {
            return None;
        }
        if let Some(Dialog::Blockers(picker)) = &mut self.dialog {
            text_input::paste(&mut picker.query, text, false, QUERY_BYTES_MAX);
            picker.selected = 0;
        } else if let Some(Dialog::Groups(picker)) = &mut self.dialog {
            picker.paste(text);
        } else if let Some(draft) = &mut self.draft {
            draft.fields[draft.focused].paste(text);
        } else if self.browser.searching {
            text_input::paste(&mut self.browser.query, text, false, QUERY_BYTES_MAX);
            self.browser.query_changed();
        }
        None
    }

    fn handle_browser(&mut self, key: KeyEvent) -> Option<Effect> {
        let compact_pane = self.compact_pane_shown();
        if key.code == KeyCode::Esc {
            if self.pending.as_ref().is_some_and(|pending| !pending.writes) {
                return Some(Effect::CancelRead);
            }
            if compact_pane == Some(CompactPane::Details) {
                self.compact_pane = CompactPane::List;
            } else {
                self.browser.clear_query();
            }
            return None;
        }
        let idle = self.pending.is_none();
        match self.keymap.action(key)? {
            KeyAction::Quit => return self.quit(),
            KeyAction::Help => self.dialog = Some(Dialog::Help { scroll: 0 }),
            KeyAction::Message => self.open_notice_details(),
            KeyAction::Navigate(navigation) => self.navigate(navigation),
            KeyAction::Search => {
                self.browser.searching = true;
                if compact_pane.is_some() {
                    self.compact_pane = CompactPane::List;
                    return None;
                }
                return self.set_records_hidden(false);
            }
            KeyAction::ToggleList => {
                return match compact_pane {
                    Some(CompactPane::List) => {
                        self.compact_pane = CompactPane::Details;
                        None
                    }
                    Some(CompactPane::Details) => {
                        self.compact_pane = CompactPane::List;
                        None
                    }
                    None => self.set_records_hidden(!self.records_hidden),
                };
            }
            KeyAction::SearchMode => self.toggle_search_mode(),
            KeyAction::Status => {
                self.browser.status = self.browser.status.next();
                self.browser.refilter();
                return self.request_reload();
            }
            KeyAction::Kind => {
                self.browser.kind = self.browser.kind.next();
                self.browser.refilter();
            }
            KeyAction::Mark => self.browser.toggle_reference(),
            KeyAction::ClearMarks => self.browser.references.clear(),
            KeyAction::Project => {
                self.dialog = Some(Dialog::Projects {
                    purpose: ProjectPurpose::Browse,
                    selected: 0,
                });
            }
            KeyAction::Refresh if idle => {
                self.loading();
                return Some(self.load());
            }
            KeyAction::NewTask if idle => return self.for_project(ProjectPurpose::NewTask),
            KeyAction::NewNote if idle => return self.for_project(ProjectPurpose::NewNote),
            KeyAction::ProposeGrouping if idle => {
                return self.for_project(ProjectPurpose::Grouping);
            }
            KeyAction::Copy => {
                if let Some(text) = self.browser.reference_text() {
                    return Some(Effect::Copy(text));
                }
                self.notify("Select a task to copy its reference.", true);
            }
            KeyAction::Export => {
                if let Some(text) = self.browser.reference_text() {
                    self.draft = Some(Draft::export(text));
                } else {
                    self.notify("Select a task to export its reference.", true);
                }
            }
            KeyAction::Edit => return self.edit_inline(),
            KeyAction::Actions if idle => self.open_actions(),
            action if idle => {
                return self.action(match action {
                    KeyAction::Metadata => TaskAction::Metadata,
                    KeyAction::Priority => TaskAction::Tier(TierField::Priority),
                    KeyAction::Effort => TaskAction::Tier(TierField::Effort),
                    KeyAction::Complete => TaskAction::Complete,
                    KeyAction::CompleteReport => TaskAction::CompleteReport,
                    KeyAction::Cancel => TaskAction::Cancel,
                    KeyAction::Backlog => TaskAction::Backlog,
                    KeyAction::Activate => TaskAction::Activate,
                    KeyAction::Delete => TaskAction::Delete,
                    _ => return None,
                });
            }
            _ => {}
        }
        None
    }

    /// Moves through records; left and right fold rows, and in the compact arrangement they also
    /// leave the details, or open them from a row that cannot expand.
    fn navigate(&mut self, navigation: Navigation) {
        let compact_pane = self.compact_pane_shown();
        match navigation {
            Navigation::Up => self.browser.move_selection(-1),
            Navigation::Down => self.browser.move_selection(1),
            Navigation::First => self.browser.move_selection(isize::MIN),
            Navigation::Last => self.browser.move_selection(isize::MAX),
            Navigation::PageUp => self.browser.scroll_preview(-10),
            Navigation::PageDown => self.browser.scroll_preview(10),
            Navigation::Left => match compact_pane {
                Some(CompactPane::Details) => self.compact_pane = CompactPane::List,
                Some(CompactPane::List) | None => {
                    self.browser.collapse_selected();
                }
            },
            Navigation::Right => match compact_pane {
                Some(CompactPane::Details) => {}
                Some(CompactPane::List) => {
                    if !self.browser.expand_selected() && self.browser.current().is_some() {
                        self.compact_pane = CompactPane::Details;
                    }
                }
                None => {
                    self.browser.expand_selected();
                }
            },
        }
    }

    fn set_records_hidden(&mut self, hidden: bool) -> Option<Effect> {
        (self.records_hidden != hidden).then(|| {
            self.records_hidden = hidden;
            Effect::RememberRecordsHidden(hidden)
        })
    }

    fn open_notice_details(&mut self) {
        self.notice.details = Some(NoticeDetails {
            scroll: 0,
            scroll_max: 0,
        });
        self.mouse_targets.clear();
    }

    fn handle_notice_details_mouse(&mut self, kind: MouseEventKind) -> bool {
        match kind {
            MouseEventKind::Down(MouseButton::Left) => self.notice.details = None,
            MouseEventKind::ScrollUp => self.scroll_notice_details(Some(Navigation::Up)),
            MouseEventKind::ScrollDown => self.scroll_notice_details(Some(Navigation::Down)),
            _ => return false,
        }
        true
    }

    fn scroll_notice_details(&mut self, navigation: Option<Navigation>) {
        let Some(details) = &mut self.notice.details else {
            return;
        };
        let mut scroll = usize::from(details.scroll);
        scroll_text(&mut scroll, usize::from(details.scroll_max) + 1, navigation);
        details.scroll = u16::try_from(scroll).unwrap_or(u16::MAX);
    }

    fn action(&mut self, action: TaskAction) -> Option<Effect> {
        let record = self.browser.current()?;
        if let Some(id) = record.id.task() {
            return Some(Effect::Work(Work::Action {
                id: id.clone(),
                action,
            }));
        }
        self.notify(
            "This action needs a task. Enter edits notes inline in nvim.",
            true,
        );
        None
    }

    fn toggle_search_mode(&mut self) {
        self.browser.search_mode = match self.browser.search_mode {
            SearchMode::Ids => SearchMode::Contents,
            SearchMode::Contents => SearchMode::Ids,
        };
        self.browser.refilter();
    }

    fn handle_search(&mut self, key: KeyEvent) -> Option<Effect> {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => self.browser.searching = false,
            KeyCode::Down => self.browser.move_selection(1),
            KeyCode::Up => self.browser.move_selection(-1),
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.toggle_search_mode();
            }
            _ => {
                if text_input::input_key(&mut self.browser.query, key, false, QUERY_BYTES_MAX) {
                    self.browser.query_changed();
                }
            }
        }
        None
    }

    /// Starts `purpose` in the browsed project, or asks for a project first.
    fn for_project(&mut self, purpose: ProjectPurpose) -> Option<Effect> {
        if let Some(project) = self.browser.project_scope.project()
            && self
                .browser
                .projects
                .iter()
                .any(|candidate| &candidate.id == project)
        {
            return self.start_for_project(purpose, project.clone());
        }
        self.dialog = Some(Dialog::Projects {
            purpose,
            selected: 0,
        });
        None
    }

    fn start_for_project(&mut self, purpose: ProjectPurpose, project: ProjectId) -> Option<Effect> {
        match purpose {
            ProjectPurpose::NewTask => Some(Effect::Work(Work::NewTask(project))),
            ProjectPurpose::NewNote => {
                self.draft = Some(Draft::new_note(project));
                None
            }
            ProjectPurpose::Grouping => {
                self.ask_local(LocalQuestion::ProposeGrouping(project));
                None
            }
            ProjectPurpose::Browse => None,
        }
    }

    fn handle_dialog(&mut self, key: KeyEvent) -> Option<Effect> {
        if key.code == KeyCode::Esc {
            let proposing = matches!(self.dialog, Some(Dialog::Grouping(_)))
                && self.pending.as_ref().is_some_and(|pending| !pending.writes);
            self.dialog = None;
            return proposing.then_some(Effect::CancelRead);
        }
        match self.dialog.take()? {
            Dialog::Help { mut scroll } => {
                if key.code != KeyCode::Enter && self.keymap.action(key) != Some(KeyAction::Help) {
                    scroll_text(&mut scroll, usize::MAX, self.keymap.navigation(key));
                    self.dialog = Some(Dialog::Help { scroll });
                }
                None
            }
            Dialog::Inspection {
                revision,
                current,
                mut scroll,
            } => {
                if key.code != KeyCode::Enter {
                    let lines = current.lines().count();
                    scroll_text(&mut scroll, lines, self.keymap.navigation(key));
                    self.dialog = Some(Dialog::Inspection {
                        revision,
                        current,
                        scroll,
                    });
                    return None;
                }
                if let Some(draft) = &mut self.draft {
                    draft.inspected(revision);
                }
                self.notify("Saved state inspected. Draft retained; Ctrl-s applies edited fields to this revision.", false);
                None
            }
            Dialog::Projects { purpose, selected } => self.handle_projects(key, purpose, selected),
            Dialog::Actions {
                id,
                mut state,
                anchor,
            } => {
                let mut selected = state.selected().unwrap_or(0);
                move_position(
                    &mut selected,
                    TaskAction::ALL.len(),
                    self.keymap.navigation(key),
                );
                if key.code == KeyCode::Enter && self.pending.is_none() {
                    return Some(Effect::Work(Work::Action {
                        id,
                        action: TaskAction::ALL[selected],
                    }));
                }
                state.select(Some(selected));
                self.dialog = Some(Dialog::Actions { id, state, anchor });
                None
            }
            Dialog::Blockers(mut picker) => {
                if let Some(text) = picker.handle_key(key) {
                    let draft = self.draft.as_mut()?;
                    draft.fields[draft.focused].set_text(&text);
                } else {
                    self.dialog = Some(Dialog::Blockers(picker));
                }
                None
            }
            Dialog::Grouping(review) => {
                self.handle_grouping_review(key, review);
                None
            }
            Dialog::Groups(mut picker) => {
                if let Some(text) = picker.handle_key(key) {
                    let draft = self.draft.as_mut()?;
                    draft.fields[draft.focused].set_text(&text);
                } else {
                    self.dialog = Some(Dialog::Groups(picker));
                }
                None
            }
        }
    }

    /// Space accepts or rejects the selected proposal, and Ctrl-s asks to apply the accepted ones.
    fn handle_grouping_review(&mut self, key: KeyEvent, mut review: Box<GroupingReview>) {
        let reviewing = self.pending.is_none() && review.items.is_some();
        let navigation = self.keymap.navigation(key);
        match (reviewing, key.code, navigation) {
            (true, KeyCode::Char('s'), _) if key.modifiers.contains(KeyModifiers::CONTROL) => {
                match review.decision() {
                    Some(decision) => self.ask_local(LocalQuestion::ApplyGrouping(decision)),
                    None => self.notify("Accept at least one proposal to apply.", true),
                }
            }
            (true, KeyCode::Char(' '), _) => review.toggle(),
            (true, _, Some(navigation)) => review.navigate(navigation),
            _ => {}
        }
        self.dialog = Some(Dialog::Grouping(review));
    }

    fn edit_inline(&self) -> Option<Effect> {
        let record = self.browser.current()?;
        Some(Effect::EditInline {
            id: record.id.clone(),
            path: record.path.clone(),
        })
    }

    fn open_actions(&mut self) {
        let Some(record) = self.browser.current() else {
            return;
        };
        let Some(id) = record.id.task() else {
            self.notify(
                "Actions need a task. Enter edits this note inline in nvim.",
                true,
            );
            return;
        };
        self.dialog = Some(Dialog::Actions {
            id: id.clone(),
            state: ListState::default().with_selected(Some(0)),
            anchor: None,
        });
    }

    pub fn inline_edit_started(&mut self, id: RecordId, screen: Arc<Mutex<NvimScreen>>) {
        self.notify(
            format!(
                "Editing {} in nvim. Ctrl-q in normal mode saves and returns; :q! discards.",
                id.as_str()
            ),
            false,
        );
        self.inline_edit = Some(InlineEdit { id, screen });
    }

    /// Reloads records so that saved edits appear even while the change feed is down.
    pub fn inline_edit_finished(&mut self, error: Option<String>) -> Option<Effect> {
        let edit = self.inline_edit.take()?;
        match error {
            Some(error) => self.notify(
                format!("{error} Changes saved before it stopped remain in the file."),
                true,
            ),
            None => self.notify(format!("Finished editing {}.", edit.id.as_str()), false),
        }
        self.request_reload()
    }

    fn handle_projects(
        &mut self,
        key: KeyEvent,
        purpose: ProjectPurpose,
        mut selected: usize,
    ) -> Option<Effect> {
        let browsing = matches!(purpose, ProjectPurpose::Browse);
        let count = self.browser.projects.len() + usize::from(browsing);
        move_position(&mut selected, count, self.keymap.navigation(key));
        if key.code != KeyCode::Enter || self.pending.is_some() {
            self.dialog = Some(Dialog::Projects { purpose, selected });
            return None;
        }
        if browsing {
            self.browser.project_scope = selected
                .checked_sub(1)
                .and_then(|index| self.browser.projects.get(index))
                .map(|project| project.id.clone())
                .into();
            self.browser.refilter();
            self.loading();
            return Some(self.load());
        }
        let project = self.browser.projects.get(selected)?.id.clone();
        self.start_for_project(purpose, project)
    }

    fn handle_draft(&mut self, key: KeyEvent) -> Option<Effect> {
        if self.pending.is_some() {
            if key.code == KeyCode::Esc
                && self.pending.as_ref().is_some_and(|pending| !pending.writes)
            {
                return Some(Effect::CancelRead);
            }
            self.notify("Waiting for the server; your draft is retained.", false);
            return None;
        }
        if key.code == KeyCode::Esc {
            if self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.dirty() && !matches!(draft.kind, DraftKind::Tier { .. }))
            {
                self.ask_local(LocalQuestion::DiscardDraft);
            } else {
                self.draft = None;
            }
            return None;
        }
        let navigation = self.keymap.navigation(key);
        let draft = self.draft.as_mut()?;
        if matches!(draft.kind, DraftKind::Tier { .. })
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            match (key.code, navigation) {
                (KeyCode::Char(digit @ '0'..='4'), _) => {
                    return self.select_tier((digit as u8 - b'0').into());
                }
                (KeyCode::Enter, _) => return self.save_draft(),
                (_, Some(Navigation::Up | Navigation::Left)) => {
                    draft.fields[0].input_key(KeyCode::Left.into());
                    return None;
                }
                (_, Some(Navigation::Down | Navigation::Right)) => {
                    draft.fields[0].input_key(KeyCode::Right.into());
                    return None;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return self.save_draft();
            }
            KeyCode::F(5) if draft.requires_inspection => {
                return Some(Effect::Work(Work::Inspect {
                    project: self.browser.project_scope.project().cloned(),
                    task: draft.target().map(|target| target.id.clone()),
                    status: self.browser.status,
                }));
            }
            KeyCode::Tab => draft.focus_next(false),
            KeyCode::BackTab => draft.focus_next(true),
            KeyCode::Enter if draft.fields[draft.focused].kind == FieldKind::Group => {
                if let DraftKind::Metadata { grouping, .. } = &draft.kind {
                    self.dialog = Some(Dialog::Groups(Box::new(GroupPicker::new(
                        grouping.group_paths.clone(),
                        &draft.fields[draft.focused].text(),
                    ))));
                }
            }
            KeyCode::Enter if draft.fields[draft.focused].kind == FieldKind::Blockers => {
                if let Err(error) = parse_blockers(&draft.fields[draft.focused].text()) {
                    self.notify(error.to_string(), true);
                    return None;
                }
                if let Some(target) = draft.target() {
                    return Some(Effect::Work(Work::Blockers {
                        exclude: target.id.clone(),
                    }));
                }
            }
            _ => draft.fields[draft.focused].input_key(key),
        }
        None
    }

    fn quit(&mut self) -> Option<Effect> {
        if self.pending.as_ref().is_some_and(|pending| pending.writes) {
            self.notify(
                "A submitted write is still running. Wait for its result before quitting.",
                true,
            );
            return None;
        }
        if self.draft.as_ref().is_some_and(Draft::dirty) {
            self.ask_local(LocalQuestion::QuitDraft);
            return None;
        }
        Some(Effect::Quit)
    }

    fn ask_local(&mut self, local: LocalQuestion) {
        let question = match &local {
            LocalQuestion::DiscardDraft | LocalQuestion::QuitDraft => Question {
                title: "Discard this draft?".into(),
                lines: vec!["Your unsaved input will be discarded.".into()],
            },
            LocalQuestion::ProposeGrouping(project) => Question {
                title: format!("Ask the grouping model about {project}?"),
                lines: vec![
                    "It reads the project's open tasks, spends model tokens, and can take up to two minutes.".into(),
                    "Nothing changes until you confirm applying its proposals.".into(),
                ],
            },
            LocalQuestion::ApplyGrouping(decision) => Question {
                title: format!("Apply {} to {}?", decision.counts(), decision.project),
                lines: vec![
                    "Accepted groups are created or filled and fold choices recorded in one change."
                        .into(),
                ],
            },
        };
        self.confirmation = Some(ConfirmationView {
            question,
            affirmative: false,
            local: Some(local),
            scroll: 0,
        });
    }

    fn answer_local(&mut self, local: LocalQuestion) -> Option<Effect> {
        match local {
            LocalQuestion::DiscardDraft => {
                self.draft = None;
                None
            }
            LocalQuestion::QuitDraft => {
                self.draft = None;
                Some(Effect::Quit)
            }
            LocalQuestion::ProposeGrouping(project) => {
                self.dialog = Some(Dialog::Grouping(Box::new(GroupingReview::new(
                    project.clone(),
                ))));
                self.notify(
                    format!("Asking the grouping model about {project}; Esc cancels."),
                    false,
                );
                Some(Effect::Work(Work::ProposeGrouping(project)))
            }
            LocalQuestion::ApplyGrouping(decision) => {
                if let Some(Dialog::Grouping(review)) = &mut self.dialog {
                    review.error = None;
                }
                Some(Effect::Work(Work::ApplyGrouping(decision)))
            }
        }
    }

    fn handle_confirmation(&mut self, key: KeyEvent) -> Option<Effect> {
        let navigation = self.keymap.navigation(key);
        let confirmation = self.confirmation.as_mut()?;
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                confirmation.affirmative = !confirmation.affirmative;
            }
            KeyCode::Char('y') => confirmation.affirmative = true,
            KeyCode::Char('n') => confirmation.affirmative = false,
            KeyCode::Enter | KeyCode::Esc => {
                let confirmed = key.code == KeyCode::Enter && confirmation.affirmative;
                let local = confirmation.local.take();
                self.confirmation = None;
                let Some(local) = local else {
                    return Some(Effect::Confirm(confirmed));
                };
                if !confirmed {
                    return None;
                }
                return self.answer_local(local);
            }
            _ => match navigation {
                Some(Navigation::Left | Navigation::Right) => {
                    confirmation.affirmative = !confirmation.affirmative;
                }
                Some(Navigation::Up | Navigation::PageUp) => {
                    confirmation.scroll = confirmation.scroll.saturating_sub(5);
                }
                Some(Navigation::Down | Navigation::PageDown) => {
                    confirmation.scroll = confirmation.scroll.saturating_add(5);
                }
                Some(Navigation::First | Navigation::Last) | None => {}
            },
        }
        None
    }

    /// Reports a failed operation with how to recover; a startup task that cannot be located
    /// still loads its project.
    fn failed(&mut self, writes: bool, message: &str) -> Option<Effect> {
        if let Some(StartupEdit::Requested(id)) = self.startup_edit.take() {
            self.notify(format!("Cannot edit {id}: {message}"), true);
            return Some(self.load());
        }
        if let Some(Dialog::Grouping(review)) = &mut self.dialog {
            review.error = Some(message.to_string());
            let recovery = if writes {
                "Applying the proposals failed; Esc returns, R refreshes saved state, and G proposes again."
            } else {
                "Proposing failed; Esc returns and G tries again."
            };
            self.notify(format!("{recovery} {message}"), true);
            return None;
        }
        let recovery = match (writes, self.draft.as_mut()) {
            (true, Some(draft)) if matches!(draft.kind, DraftKind::Export { .. }) => {
                draft.requires_inspection = false;
                "Draft retained. Choose a new path and retry. "
            }
            (true, Some(draft)) => {
                draft.requires_inspection = true;
                "Draft retained. F5 inspects saved state before retrying. "
            }
            (true, None) => "Inspect saved state with r before retrying. ",
            (false, Some(draft)) if draft.requires_inspection => {
                "Draft retained. F5 inspects saved state again; Esc returns. "
            }
            (false, Some(_)) => "Draft retained. Enter retries blocker selection; Esc returns. ",
            (false, None) => "Press r to refresh or Esc to return. ",
        };
        self.notify(format!("{recovery}{message}"), true);
        None
    }

    fn loaded(&mut self, snapshot: Snapshot) -> Option<Effect> {
        let warning = snapshot.warnings.first().cloned();
        self.browser.replace(snapshot);
        if let Some(warning) = warning {
            self.notify(warning, true);
        } else if self.notice.kind == NoticeKind::Loading {
            // The header's counts already confirm the load.
            self.notify(String::new(), false);
        }
        let Some(StartupEdit::Located { id, path }) = self.startup_edit.take() else {
            return None;
        };
        let id = RecordId::Task(id);
        self.browser.select_record(&id);
        Some(Effect::EditInline { id, path })
    }

    pub fn finished(&mut self, id: u64, result: Result<Outcome, String>) -> Option<Effect> {
        if self.pending.as_ref().is_none_or(|pending| pending.id != id) {
            return None;
        }
        let writes = self.pending.take().is_some_and(|pending| pending.writes);
        self.mouse_targets.clear();
        self.confirmation = None;
        match result {
            Err(message) => return self.failed(writes, &message),
            Ok(Outcome::Loaded(snapshot)) => return self.loaded(snapshot),
            Ok(Outcome::Draft(draft)) => {
                let advice = if matches!(draft.kind, DraftKind::Tier { .. }) {
                    "Click a value or press 0–4 to save · arrows choose · Enter saves · Esc returns."
                } else {
                    "Ctrl-s saves · Tab changes fields · Esc returns."
                };
                self.draft = Some(*draft);
                self.notify(advice, false);
            }
            Ok(Outcome::Blockers { candidates, hidden }) => {
                let marked = self
                    .draft
                    .as_ref()
                    .and_then(|draft| {
                        parse_blockers(&draft.fields[draft.focused].text())
                            .ok()
                            .flatten()
                    })
                    .map_or_default(|ids| ids.into_iter().collect());
                self.dialog = Some(Dialog::Blockers(Box::new(BlockerPicker::new(
                    candidates, marked,
                ))));
                if hidden > 0 {
                    self.notify(
                        format!("{hidden} tasks hidden. Enter other blocker IDs in the draft."),
                        false,
                    );
                }
            }
            Ok(Outcome::Saved { message }) => {
                self.draft = None;
                if matches!(self.dialog, Some(Dialog::Grouping(_))) {
                    self.dialog = None;
                }
                self.notify(message, false);
                return Some(self.load());
            }
            Ok(Outcome::GroupingProposals(proposals)) => {
                let Some(Dialog::Grouping(review)) = &mut self.dialog else {
                    return None;
                };
                if proposals.is_empty() {
                    let project = review.project.clone();
                    self.dialog = None;
                    self.notify(
                        format!("The grouping model proposed nothing for {project}."),
                        false,
                    );
                } else {
                    review.proposed(proposals);
                    self.notify(
                        "Space accepts or rejects a proposal; Ctrl-s applies the accepted ones.",
                        false,
                    );
                }
            }
            Ok(Outcome::Exported(path)) => {
                self.draft = None;
                self.notify(format!("Exported references to {}", path.display()), false);
            }
            Ok(Outcome::LocatedTask { id, path, status }) => {
                self.browser.status = status.into();
                self.startup_edit = Some(StartupEdit::Located { id, path });
                return Some(self.load());
            }
            Ok(Outcome::Aborted) => self.notify("Cancelled; no approval was sent.", false),
            Ok(Outcome::Inspected {
                snapshot,
                revision,
                current,
            }) => {
                self.browser.replace(snapshot);
                self.dialog = Some(Dialog::Inspection {
                    revision,
                    current,
                    scroll: 0,
                });
                self.notify(
                    "Inspect saved state. Enter enables another save; Esc keeps the draft locked.",
                    false,
                );
            }
        }
        None
    }
}

fn scroll_text(scroll: &mut usize, lines: usize, navigation: Option<Navigation>) {
    *scroll = match navigation {
        Some(Navigation::Up) => scroll.saturating_sub(1),
        Some(Navigation::Down) => scroll.saturating_add(1),
        Some(Navigation::PageUp) => scroll.saturating_sub(10),
        Some(Navigation::PageDown) => scroll.saturating_add(10),
        Some(Navigation::First) => 0,
        Some(Navigation::Last) => lines.saturating_sub(1),
        Some(Navigation::Left | Navigation::Right) | None => *scroll,
    }
    .min(lines.saturating_sub(1));
}

fn move_position(position: &mut usize, count: usize, navigation: Option<Navigation>) {
    *position = match navigation {
        Some(Navigation::Up) => position.saturating_sub(1),
        Some(Navigation::Down) => position.saturating_add(1).min(count.saturating_sub(1)),
        Some(Navigation::First) => 0,
        Some(Navigation::Last) => count.saturating_sub(1),
        Some(Navigation::PageUp | Navigation::PageDown | Navigation::Left | Navigation::Right)
        | None => *position,
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{app, snapshot};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn startup_task_loads_its_status_then_edits_it_or_reports_why_not() {
        use pwf_models::task::TaskStatus;

        use crate::browser::StatusFilter;

        let pending = || Pending {
            id: 1,
            writes: false,
        };
        let mut app = App::new(ProjectScope::All);
        app.startup_edit = Some(StartupEdit::Requested("pwf7".parse().unwrap()));
        assert!(
            matches!(app.startup(), Effect::Work(Work::LocateTask(id)) if id.as_ref() == "PWF-0007")
        );
        app.pending = Some(pending());
        let located = Outcome::LocatedTask {
            id: "pwf7".parse().unwrap(),
            path: "/tasks/PWF-0007.md".into(),
            status: TaskStatus::Done,
        };
        assert!(matches!(
            app.finished(1, Ok(located)),
            Some(Effect::Work(Work::Load {
                status: StatusFilter::Done,
                ..
            }))
        ));
        app.browser.status = StatusFilter::Active;
        app.pending = Some(pending());
        assert!(matches!(
            app.finished(1, Ok(Outcome::Loaded(snapshot()))),
            Some(Effect::EditInline { id, path }) if id.as_str() == "PWF-0007" && path == std::path::Path::new("/tasks/PWF-0007.md")
        ));
        assert_eq!(
            app.browser.current().map(|record| record.id.as_str()),
            Some("PWF-0007")
        );
        app.pending = Some(pending());
        assert!(app.finished(1, Ok(Outcome::Loaded(snapshot()))).is_none());

        app.startup_edit = Some(StartupEdit::Requested("pwf9".parse().unwrap()));
        app.pending = Some(pending());
        assert!(matches!(
            app.finished(1, Err("No task PWF-0009.".into())),
            Some(Effect::Work(Work::Load { .. }))
        ));
        assert!(app.notice.is_error() && app.notice.text.contains("Cannot edit PWF-0009"));
        assert!(app.startup_edit.is_none());
    }

    #[test]
    fn change_feed_reloads_when_idle_defers_while_busy_and_marks_staleness() {
        let mut app = app();
        assert!(matches!(
            app.feed_event(FeedEvent::Live),
            Some(Effect::Work(Work::Load { .. }))
        ));
        assert_eq!(app.feed, FeedState::Live);

        app.pending = Some(Pending {
            id: 1,
            writes: true,
        });
        assert!(app.feed_event(FeedEvent::Changed).is_none());
        assert!(app.feed_event(FeedEvent::Changed).is_none());
        assert!(app.deferred_reload().is_none());
        app.pending = None;
        assert!(matches!(
            app.deferred_reload(),
            Some(Effect::Work(Work::Load { .. }))
        ));
        assert!(app.deferred_reload().is_none());

        assert!(
            app.feed_event(FeedEvent::Disconnected {
                reason: "connection reset".into()
            })
            .is_none()
        );
        assert!(matches!(app.feed, FeedState::Stale { .. }));
        app.feed_event(FeedEvent::Changed);
        app.loading_records();
        assert!(app.deferred_reload().is_none());
    }

    #[test]
    fn search_shortcut_shows_the_list_and_types_into_the_query_until_esc() {
        let mut app = app();
        app.records_hidden = true;
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('/'))),
            Some(Effect::RememberRecordsHidden(false))
        ));
        assert!(!app.records_hidden);
        for character in "pwf7".chars() {
            assert!(app.handle_key(key(KeyCode::Char(character))).is_none());
        }
        assert_eq!(app.browser.query.lines(), ["pwf7"]);
        assert_eq!(app.browser.visible.len(), 1);
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.browser.searching);
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('q'))),
            Some(Effect::Quit)
        ));
    }

    #[test]
    fn frst_navigate_lists_pickers_and_confirmations_and_bindings_are_replaceable() {
        use pwf_client::key_bindings::KeyBindings;

        use crate::test_support::task_target;

        let mut app = app();
        let plain = |character| key(KeyCode::Char(character));
        app.handle_key(plain('s'));
        assert_eq!(app.browser.selected, 1);
        app.handle_key(plain('f'));
        assert_eq!(app.browser.selected, 0);
        let status = app.browser.status;
        assert!(app.handle_key(plain('r')).is_none());
        assert!(app.handle_key(plain('t')).is_none());
        assert!(app.draft.is_none() && app.dialog.is_none() && app.pending.is_none());
        app.handle_key(KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT));
        assert_ne!(app.browser.status, status);

        app.draft = Some(Draft::tier(task_target(), TierField::Priority));
        let before = app.draft.as_ref().unwrap().fields[0].text();
        app.handle_key(plain('t'));
        let after = app.draft.as_ref().unwrap().fields[0].text();
        assert_ne!(after, before);
        app.handle_key(plain('r'));
        assert_eq!(app.draft.as_ref().unwrap().fields[0].text(), before);
        app.draft = None;

        app.ask_local(LocalQuestion::DiscardDraft);
        app.handle_key(plain('t'));
        assert!(app.confirmation.as_ref().unwrap().affirmative);
        app.handle_key(plain('r'));
        assert!(!app.confirmation.as_ref().unwrap().affirmative);
        app.handle_key(key(KeyCode::Esc));

        let mut app = crate::test_support::app();
        app.keymap = Keymap::new(&KeyBindings {
            keys_by_action: [("up".to_string(), vec!["ctrl-p".to_string()])].into(),
        })
        .unwrap();
        app.handle_key(plain('s'));
        app.handle_key(plain('f'));
        app.handle_key(key(KeyCode::Up));
        assert_eq!(app.browser.selected, 1);
        app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert_eq!(app.browser.selected, 0);
    }

    #[test]
    fn left_and_right_fold_rows_and_searches_reveal_members() {
        let mut app = app();
        app.browser.replace(crate::test_support::folded_snapshot());
        let plain = |character| key(KeyCode::Char(character));
        app.handle_key(plain('t'));
        assert_eq!(app.browser.visible.len(), 5);
        app.handle_key(plain('s'));
        app.handle_key(key(KeyCode::Left));
        assert_eq!(app.browser.selected, 0);
        app.handle_key(plain('r'));
        assert_eq!(app.browser.visible.len(), 3);
        app.handle_key(plain('/'));
        app.paste("foo13");
        assert_eq!(
            app.browser.current().map(|record| record.id.as_str()),
            Some("FOO-0013")
        );
        app.handle_key(key(KeyCode::Esc));
        app.handle_key(key(KeyCode::Esc));
        assert!(app.browser.query.is_empty());
        assert_eq!(app.browser.visible.len(), 5);
        assert_eq!(
            app.browser.current().map(|record| record.id.as_str()),
            Some("FOO-0013")
        );
    }

    #[test]
    fn tier_shortcuts_save_one_field_and_respect_input_and_write_states() -> anyhow::Result<()> {
        use pwf_models::task::{EffortTier, PriorityTier};

        use crate::{draft::Mutation, test_support::task_target};

        let mut app = app();
        for (field, shortcut) in [(TierField::Priority, 'P'), (TierField::Effort, 'E')] {
            assert!(matches!(
                app.handle_key(KeyEvent::new(KeyCode::Char(shortcut), KeyModifiers::SHIFT)),
                Some(Effect::Work(Work::Action { action: TaskAction::Tier(actual), .. })) if actual == field
            ));
            app.draft = Some(Draft::tier(task_target(), field));
            let Some(Effect::Work(Work::Submit(Mutation::UpdateTask(edit)))) =
                app.handle_key(key(KeyCode::Char('4')))
            else {
                anyhow::bail!("choosing a tier must save it");
            };
            assert_eq!(edit.target.revision, task_target().revision);
            assert_eq!(edit.title, edit.target.title);
            assert_eq!(edit.tags, edit.target.tags);
            assert_eq!(edit.blocked_by, edit.target.blocked_by);
            match field {
                TierField::Priority => {
                    assert_eq!(edit.priority, Some(PriorityTier::Highest));
                    assert_eq!(edit.effort, edit.target.effort);
                }
                TierField::Effort => {
                    assert_eq!(edit.effort, Some(EffortTier::Highest));
                    assert_eq!(edit.priority, edit.target.priority);
                }
            }
            app.pending = Some(Pending {
                id: 1,
                writes: true,
            });
            assert!(app.handle_key(key(KeyCode::Char('0'))).is_none());
            app.finished(1, Err("connection lost".into()));
            assert!(app.handle_key(key(KeyCode::Char('0'))).is_none());
            assert!(app.handle_key(key(KeyCode::Enter)).is_none());
            assert_eq!(app.draft.as_ref().unwrap().fields[0].text(), "highest");
            assert!(
                matches!(app.handle_key(key(KeyCode::F(5))), Some(Effect::Work(Work::Inspect { task: Some(id), .. })) if id == task_target().id)
            );
            app.handle_key(key(KeyCode::Esc));
            assert!(app.draft.is_none());
            assert!(app.confirmation.is_none());
        }
        app.draft = Some(Draft::tier(task_target(), TierField::Priority));
        assert!(app.handle_key(key(KeyCode::Enter)).is_none());
        assert!(app.draft.is_none());
        app.draft = Some(Draft::tier(task_target(), TierField::Priority));
        app.handle_key(key(KeyCode::Up));
        assert!(
            matches!(app.handle_key(key(KeyCode::Enter)), Some(Effect::Work(Work::Submit(Mutation::UpdateTask(edit)))) if edit.priority == Some(PriorityTier::Medium))
        );
        app.draft = None;
        app.handle_key(key(KeyCode::Char('/')));
        app.handle_key(key(KeyCode::Char('P')));
        assert_eq!(app.browser.query.lines(), ["P"]);
        assert!(app.draft.is_none());
        Ok(())
    }

    #[test]
    fn group_field_completes_from_the_project_groups() {
        use crate::{draft::TaskGrouping, test_support::task_target};

        let mut app = app();
        app.draft = Some(Draft::metadata(
            task_target(),
            TaskGrouping {
                group_paths: vec!["release_prep".into(), "docs".into()],
                ..TaskGrouping::default()
            },
        ));
        for _ in 0..5 {
            app.handle_key(key(KeyCode::Tab));
        }
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.dialog, Some(Dialog::Groups(_))));
        app.paste("doc");
        app.handle_key(key(KeyCode::Down));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.dialog.is_none());
        let draft = app.draft.as_ref().unwrap();
        assert_eq!(draft.fields[draft.focused].text(), "docs");
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Esc));
        assert!(app.dialog.is_none());
        assert_eq!(app.draft.as_ref().unwrap().fields[5].text(), "docs");
    }

    fn propose_grouping_key() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT)
    }

    fn confirm(app: &mut App) -> Option<Effect> {
        app.handle_key(key(KeyCode::Char('y')));
        app.handle_key(key(KeyCode::Enter))
    }

    #[test]
    fn grouping_proposals_start_only_after_confirmation() {
        let pending = |id| Some(Pending { id, writes: false });
        let mut app = app();
        app.handle_key(propose_grouping_key());
        assert!(matches!(
            app.dialog,
            Some(Dialog::Projects {
                purpose: ProjectPurpose::Grouping,
                ..
            })
        ));
        assert!(app.handle_key(key(KeyCode::Enter)).is_none());
        assert!(!app.confirmation.as_ref().unwrap().affirmative);
        assert!(app.handle_key(key(KeyCode::Enter)).is_none());
        assert!(app.dialog.is_none() && app.confirmation.is_none());

        app.handle_key(propose_grouping_key());
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            confirm(&mut app),
            Some(Effect::Work(Work::ProposeGrouping(project))) if project.as_ref() == "PWF"
        ));
        app.pending = pending(1);
        assert!(matches!(
            app.handle_key(key(KeyCode::Esc)),
            Some(Effect::CancelRead)
        ));
        assert!(app.dialog.is_none());

        app.browser.project_scope = ProjectScope::Project("PWF".parse().unwrap());
        app.pending = None;
        assert!(app.handle_key(propose_grouping_key()).is_none());
        assert!(matches!(
            confirm(&mut app),
            Some(Effect::Work(Work::ProposeGrouping(_)))
        ));
        app.pending = pending(2);
        app.finished(2, Err("grouping model timed out".into()));
        assert!(app.notice.is_error() && app.notice.text.contains("timed out"));
        assert!(matches!(&app.dialog, Some(Dialog::Grouping(review)) if review.error.is_some()));
        app.handle_key(key(KeyCode::Esc));

        app.handle_key(propose_grouping_key());
        confirm(&mut app);
        app.pending = pending(3);
        app.finished(3, Ok(Outcome::GroupingProposals(Vec::new())));
        assert!(app.dialog.is_none());
        assert!(app.notice.text.contains("proposed nothing"));
    }

    #[test]
    fn grouping_review_applies_accepted_items_only_after_confirmation() -> anyhow::Result<()> {
        use pwf_models::task::FoldChoice;

        use crate::grouping_review::{FoldProposal, Proposal};

        let fold = |raw: &str| {
            Proposal::Fold(FoldProposal {
                task: raw.parse().unwrap(),
                choice: FoldChoice::Followup,
                reason: "continues its blocker".into(),
            })
        };
        let pending = |id, writes| Some(Pending { id, writes });
        let mut app = app();
        app.browser.project_scope = ProjectScope::Project("PWF".parse().unwrap());
        app.handle_key(propose_grouping_key());
        confirm(&mut app);
        app.pending = pending(1, false);
        app.finished(
            1,
            Ok(Outcome::GroupingProposals(vec![fold("pwf7"), fold("pwf8")])),
        );
        app.handle_key(key(KeyCode::Char(' ')));
        let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert!(app.handle_key(save).is_none());
        assert!(app.handle_key(key(KeyCode::Esc)).is_none());
        assert!(
            matches!(&app.dialog, Some(Dialog::Grouping(review)) if review.accepted_count() == 1)
        );
        assert!(app.handle_key(save).is_none());
        let Some(Effect::Work(Work::ApplyGrouping(decision))) = confirm(&mut app) else {
            anyhow::bail!("confirming Ctrl-s must apply the accepted proposals");
        };
        assert_eq!(decision.folds.len(), 1);
        assert_eq!(decision.folds[0].task.as_ref(), "PWF-0008");
        app.pending = pending(2, true);
        app.finished(2, Err("PWF-0008 joined a group since the proposal".into()));
        assert!(matches!(&app.dialog, Some(Dialog::Grouping(review)) if review.items.is_some()));
        assert!(app.notice.text.contains("R refreshes"));
        app.handle_key(key(KeyCode::Down));
        app.handle_key(key(KeyCode::Char(' ')));
        assert!(app.handle_key(save).is_none());
        assert!(app.notice.is_error() && app.confirmation.is_none());
        app.handle_key(key(KeyCode::Char(' ')));
        app.handle_key(save);
        assert!(confirm(&mut app).is_some());
        app.pending = pending(3, true);
        assert!(matches!(
            app.finished(
                3,
                Ok(Outcome::Saved {
                    message: decision.summary()
                })
            ),
            Some(Effect::Work(Work::Load { .. }))
        ));
        assert!(app.dialog.is_none());
        Ok(())
    }

    #[test]
    fn keyboard_journey_searches_contents_marks_references_and_opens_actions() {
        let mut app = app();
        app.handle_key(key(KeyCode::Char('/')));
        app.paste("saved markdown");
        assert_eq!(app.browser.visible, Vec::<usize>::new());
        app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL));
        assert_eq!(app.browser.visible.len(), 2);
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Char(' ')));
        assert!(
            matches!(app.handle_key(key(KeyCode::Char('y'))), Some(Effect::Copy(text)) if text == "[[PWF-0007]]")
        );
        app.handle_key(key(KeyCode::Char('x')));
        app.paste("references.md");
        assert!(matches!(
            app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)),
            Some(Effect::Work(Work::Submit(
                crate::draft::Mutation::Export { .. }
            )))
        ));
        app.pending = Some(Pending {
            id: 1,
            writes: true,
        });
        assert!(
            app.finished(1, Ok(Outcome::Exported("references.md".into())))
                .is_none()
        );
        assert_eq!(
            app.browser.reference_text().as_deref(),
            Some("[[PWF-0007]]")
        );
        app.handle_key(key(KeyCode::Char('o')));
        assert!(matches!(app.dialog, Some(Dialog::Actions { .. })));
        assert!(matches!(
            app.handle_key(key(KeyCode::Enter)),
            Some(Effect::Work(Work::Action {
                action: TaskAction::Metadata,
                ..
            }))
        ));
    }

    #[test]
    fn editor_completion_reloads_after_an_overlapping_read_even_when_the_feed_is_stale() {
        for error in [None, Some("nvim stopped after saving".to_string())] {
            let mut app = app();
            let id = app.browser.current().unwrap().id.clone();
            app.inline_edit_started(id, Arc::new(Mutex::new(NvimScreen::new())));
            app.feed = FeedState::Stale {
                reason: "change feed disconnected".into(),
            };
            app.pending = Some(Pending {
                id: 41,
                writes: false,
            });
            assert!(app.inline_edit_finished(error.clone()).is_none());
            assert!(app.inline_edit.is_none());
            assert_eq!(app.notice.is_error(), error.is_some());
            assert!(app.deferred_reload().is_none());

            let mut stale = snapshot();
            stale.records[0].set_body("Content read before the inline save".into());
            assert!(app.finished(41, Ok(Outcome::Loaded(stale))).is_none());
            assert_eq!(
                app.browser.current().unwrap().body(),
                "Content read before the inline save"
            );
            assert!(matches!(
                app.deferred_reload(),
                Some(Effect::Work(Work::Load { .. }))
            ));
            assert!(app.deferred_reload().is_none());

            app.pending = Some(Pending {
                id: 42,
                writes: false,
            });
            let mut saved = snapshot();
            saved.records[0].set_body("Saved inline content".into());
            assert!(app.finished(42, Ok(Outcome::Loaded(saved))).is_none());
            assert_eq!(
                app.browser.current().unwrap().body(),
                "Saved inline content"
            );
            assert_eq!(app.notice.is_error(), error.is_some());
        }
    }

    #[test]
    fn inline_editing_receives_every_input_until_nvim_exits() {
        let mut app = app();
        assert!(
            matches!(app.handle_key(key(KeyCode::Enter)), Some(Effect::EditInline { id, path }) if id.as_str() == "PWF-0007" && path == std::path::Path::new("/tasks/PWF-0007.md"))
        );
        app.handle_key(key(KeyCode::Down));
        assert!(
            matches!(app.handle_key(key(KeyCode::Enter)), Some(Effect::EditInline { id, .. }) if id.as_str() == "PWF-NOTE-0001")
        );
        app.handle_key(key(KeyCode::Char('o')));
        assert!(app.dialog.is_none());
        assert!(app.notice.is_error());

        let id = app.browser.current().unwrap().id.clone();
        app.inline_edit_started(id, Arc::new(Mutex::new(NvimScreen::new())));
        app.editor_area = Rect::new(10, 5, 20, 8);
        for input in [
            key(KeyCode::Char('q')),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
            key(KeyCode::Esc),
            key(KeyCode::Enter),
        ] {
            assert!(
                matches!(app.handle_key(input), Some(Effect::EditorInput(NvimInput::Key(sent))) if sent == input)
            );
        }
        assert!(
            matches!(app.paste("pasted"), Some(Effect::EditorInput(NvimInput::Paste(text))) if text == "pasted")
        );
        let click = |column, row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(
            app.handle_mouse(click(12, 6)),
            (
                false,
                Some(Effect::EditorInput(NvimInput::Mouse {
                    row: 1,
                    column: 2,
                    ..
                }))
            )
        ));
        assert!(matches!(app.handle_mouse(click(9, 6)), (false, None)));

        assert!(matches!(
            app.inline_edit_finished(None),
            Some(Effect::Work(Work::Load { .. }))
        ));
        assert!(app.inline_edit.is_none());
        assert!(matches!(
            app.handle_key(key(KeyCode::Char('q'))),
            Some(Effect::Quit)
        ));
    }

    #[test]
    fn search_cursor_moves_keep_selection_and_preview_until_the_query_changes() {
        let mut app = app();
        app.handle_key(KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
        app.handle_key(key(KeyCode::Char('/')));
        app.paste("saved");
        app.handle_key(key(KeyCode::Down));
        let scroll = app.browser.preview_scroll;
        for input in [
            key(KeyCode::Home),
            key(KeyCode::End),
            key(KeyCode::Left),
            key(KeyCode::Right),
            key(KeyCode::Delete),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL),
            key(KeyCode::F(12)),
        ] {
            app.handle_key(input);
            assert_eq!(app.browser.query.lines(), ["saved"]);
            assert_eq!(app.browser.selected, 1, "{input:?}");
            assert_eq!(app.browser.preview_scroll, scroll, "{input:?}");
        }
        app.handle_key(key(KeyCode::Char('x')));
        assert_eq!(app.browser.visible, Vec::<usize>::new());
        app.handle_key(key(KeyCode::Backspace));
        assert_eq!(app.browser.visible.len(), 2);
        assert_eq!(app.browser.selected, 0);
    }

    #[test]
    fn discard_and_server_confirmations_default_to_no() {
        let mut app = app();
        app.draft = Some(Draft::new_note("pwf".parse().unwrap()));
        app.paste("A retained draft");
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.confirmation.as_ref().unwrap().affirmative);
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            app.draft.as_ref().unwrap().fields[0].text(),
            "A retained draft"
        );
        app.ask_server(Question {
            title: "Delete?".into(),
            lines: vec!["Hard delete".into()],
        });
        assert!(matches!(
            app.handle_key(key(KeyCode::Enter)),
            Some(Effect::Confirm(false))
        ));
        app.ask_server(Question {
            title: "Delete?".into(),
            lines: Vec::new(),
        });
        app.handle_key(key(KeyCode::Char('y')));
        assert!(matches!(
            app.handle_key(key(KeyCode::Esc)),
            Some(Effect::Confirm(false))
        ));
    }

    #[test]
    fn failed_creation_keeps_draft_and_requires_explicit_inspection() {
        let mut app = app();
        app.draft = Some(Draft::new_task(
            "pwf".parse().unwrap(),
            "default".into(),
            "## Goals\n\n",
        ));
        app.paste("Keep my title");
        app.pending = Some(Pending {
            id: 1,
            writes: true,
        });
        assert!(app.finished(1, Err("connection lost".into())).is_none());
        assert_eq!(
            app.draft.as_ref().unwrap().fields[0].text(),
            "Keep my title"
        );
        assert!(
            app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL))
                .is_none()
        );
        assert!(matches!(
            app.handle_key(key(KeyCode::F(5))),
            Some(Effect::Work(Work::Inspect { task: None, .. }))
        ));
        for (id, code, requires_inspection) in [(2, KeyCode::Esc, true), (3, KeyCode::Enter, false)]
        {
            app.pending = Some(Pending { id, writes: false });
            app.finished(
                id,
                Ok(Outcome::Inspected {
                    snapshot: snapshot(),
                    revision: None,
                    current: "Saved records".into(),
                }),
            );
            app.handle_key(key(code));
            let draft = app.draft.as_ref().unwrap();
            assert_eq!(draft.requires_inspection, requires_inspection);
            assert_eq!(draft.fields[0].text(), "Keep my title");
        }
    }

    #[test]
    fn cancelled_reads_ignore_late_results_and_submitted_writes_prevent_quit() {
        let mut app = app();
        app.pending = Some(Pending {
            id: 2,
            writes: false,
        });
        assert!(matches!(
            app.handle_key(key(KeyCode::Esc)),
            Some(Effect::CancelRead)
        ));
        app.pending = None;
        app.finished(
            2,
            Ok(Outcome::Draft(Box::new(Draft::new_note(
                "pwf".parse().unwrap(),
            )))),
        );
        assert!(app.draft.is_none());
        app.pending = Some(Pending {
            id: 3,
            writes: true,
        });
        assert!(app.handle_key(key(KeyCode::Char('q'))).is_none());
        assert!(app.notice.is_error());
    }
}
