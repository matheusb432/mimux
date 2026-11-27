mod editor;
mod render;
mod rows;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeMap;

use gtl_models::{
    paths::ProjectName,
    projects::{
        catalogue::{ProjectId, ProjectStatus, ProjectStatusFilter},
        scope::ProjectScopeFilter,
    },
    settings::ProjectsSort,
    tui_keybindings::{TuiKeybindingAction, TuiKeybindingScope, TuiKeybindings},
};
use gtl_wire::viewer::{
    ViewerUserSettings,
    projects::{
        ListViewerProjects, SetViewerProjectStatus, ViewerProject, ViewerProjectPage,
        ViewerProjectSelection, ViewerProjectStatusUpdate, ViewerProjectsCursor,
        ViewerProjectsPageSize,
    },
};
use ratatui::{
    crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};

pub(super) use self::{editor::ProjectSave, render::draw};
use self::{
    editor::{EditorOutcome, ProjectEditor},
    rows::StatusRecord,
};
use super::{
    backend::StatusReport,
    chrome::{self, Page},
    dialog::DialogChoice,
    keys,
    motion::Direction,
    push::{self, PushDialog, PushId, PushReview, PushStart},
    screen::{Control, ScreenExit, Target},
    views::View,
};

pub(super) const PAGE_SIZE: u32 = 100;
const WHEEL_STEP_ROWS: usize = 1;
const CONTROLS: [Control; 11] = [
    Control::new(TuiKeybindingAction::Select, "Open"),
    Control::new(TuiKeybindingAction::EditProject, "Edit"),
    Control::new(TuiKeybindingAction::ToggleProjectPaused, "Pause"),
    Control::new(TuiKeybindingAction::Push, "Push"),
    Control::new(TuiKeybindingAction::FilterProjects, "Filter"),
    Control::new(TuiKeybindingAction::ToggleProjectScope, "Scope"),
    Control::new(TuiKeybindingAction::SortProjects, "Sort"),
    Control::new(TuiKeybindingAction::Refresh, "Refresh"),
    Control::new(TuiKeybindingAction::OpenSettings, "Settings"),
    Control::new(TuiKeybindingAction::Help, "Help"),
    Control::EXIT,
];

pub(super) enum ProjectsCommand {
    None,
    Show(View),
    Close,
    Open(ViewerProject),
    Push(ViewerProject),
    StartPush(PushStart),
    SetStatus(SetViewerProjectStatus),
    Save(Box<ProjectSave>),
    SaveSort(ProjectsSort),
}

enum Mode {
    List,
    Help { offset: u16 },
    Editor(ProjectEditor),
    Push(PushDialog),
}

/// Where the selection lands once a requested page arrives.
enum Landing {
    Project(ProjectId),
    First,
    Last,
}

pub(super) struct Projects {
    filter: ProjectStatusFilter,
    scope: ProjectScopeFilter,
    sort: ProjectsSort,
    cursor: ViewerProjectsCursor,
    page: Option<ViewerProjectPage>,
    page_wanted: Option<ViewerProjectsCursor>,
    landing: Landing,
    loading: bool,
    statuses_followed: bool,
    statuses: BTreeMap<ProjectId, StatusRecord>,
    selected: usize,
    scroll: usize,
    pub status: String,
    pub push_progress: push::PushProgress,
    mode: Mode,
    pub exit: ScreenExit,
    page_layout: Page,
    list: Rect,
    targets: Vec<(Rect, Target)>,
    pub hover: Option<Target>,
}

impl Projects {
    pub fn new(sort: ProjectsSort, scope: ProjectScopeFilter) -> Self {
        Self {
            filter: ProjectStatusFilter::Active,
            scope,
            sort,
            cursor: ViewerProjectsCursor::First,
            page: None,
            page_wanted: Some(ViewerProjectsCursor::First),
            landing: Landing::First,
            loading: false,
            statuses_followed: false,
            statuses: BTreeMap::new(),
            selected: 0,
            scroll: 0,
            status: String::new(),
            push_progress: push::PushProgress::default(),
            mode: Mode::List,
            exit: ScreenExit::Quit,
            page_layout: Page::default(),
            list: Rect::default(),
            targets: Vec::new(),
            hover: None,
        }
    }

    pub const fn scope(&self) -> ProjectScopeFilter {
        self.scope
    }

    pub const fn sort(&self) -> ProjectsSort {
        self.sort
    }

    fn projects(&self) -> &[ViewerProject] {
        self.page.as_ref().map_or(&[], ViewerProjectPage::projects)
    }

    fn selected_project(&self) -> Option<&ViewerProject> {
        self.projects().get(self.selected)
    }

    /// Uses the saved order, reloading when it differs from the shown one.
    pub fn set_sort(&mut self, sort: ProjectsSort) {
        if sort != self.sort {
            self.sort = sort;
            self.reload_from_start();
        }
    }

    pub fn refresh(&mut self) {
        self.landing = self.keep_selection();
        self.page_wanted = Some(self.cursor.clone());
    }

    fn reload_from_start(&mut self) {
        self.landing = self.keep_selection();
        self.page_wanted = Some(ViewerProjectsCursor::First);
    }

    fn keep_selection(&self) -> Landing {
        self.selected_project().map_or(Landing::First, |project| {
            Landing::Project(project.id.clone())
        })
    }

    /// Takes the page the runtime should load next, if one is wanted.
    pub fn take_page_request(&mut self) -> Option<ListViewerProjects> {
        let cursor = self.page_wanted.take()?;
        self.cursor = cursor.clone();
        self.loading = true;
        Some(ListViewerProjects {
            cursor,
            page_size: ViewerProjectsPageSize::try_new(PAGE_SIZE).unwrap_or_default(),
            sort: Some(self.sort),
            status: self.filter,
            scope: self.scope,
        })
    }

    pub fn page_loaded(
        &mut self,
        result: anyhow::Result<ViewerProjectPage>,
        describe_failure: fn(&anyhow::Error) -> String,
    ) {
        self.loading = false;
        let page = match result {
            Ok(page) => page,
            Err(error) => {
                self.status = describe_failure(&error);
                return;
            }
        };
        self.statuses
            .retain(|id, _| page.projects().iter().any(|project| &project.id == id));
        let last = page.projects().len().saturating_sub(1);
        self.selected = match &self.landing {
            Landing::First => 0,
            Landing::Last => last,
            Landing::Project(id) => page
                .projects()
                .iter()
                .position(|project| &project.id == id)
                .unwrap_or_else(|| self.selected.min(last)),
        };
        self.page = Some(page);
        self.statuses_followed = false;
    }

    /// The projects whose statuses the runtime should start following, once per loaded page.
    pub fn take_status_selection(&mut self) -> Option<ViewerProjectSelection> {
        if self.statuses_followed || self.projects().is_empty() {
            return None;
        }
        self.statuses_followed = true;
        let mut ids = self
            .projects()
            .iter()
            .map(|project| project.id.clone())
            .collect::<Vec<_>>();
        ids.sort();
        ViewerProjectSelection::try_from(ids).ok()
    }

    /// Lets the next shown frame query statuses again, after the runtime stopped following them.
    pub const fn statuses_stopped(&mut self) {
        self.statuses_followed = false;
    }

    /// Marks every shown status stale once following them ended on its own, as when the server
    /// restarts or cannot be reached, so rows ask for a refresh instead of waiting.
    pub fn statuses_ended(&mut self) {
        let ids = self
            .projects()
            .iter()
            .map(|project| project.id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            self.statuses.entry(id).or_default().stale = true;
        }
    }

    pub fn status_reported(&mut self, report: StatusReport) {
        match report {
            StatusReport::Queried { project_id, result } => {
                let record = self.statuses.entry(project_id).or_default();
                match result {
                    Ok(status) => {
                        record.value = Some(status);
                        record.stale = false;
                    }
                    Err(_) => record.stale = true,
                }
            }
            StatusReport::Changed(ViewerProjectStatusUpdate::Status(status)) => {
                let record = self.statuses.entry(status.project_id.clone()).or_default();
                record.value = Some(status);
                record.stale = false;
            }
            StatusReport::Changed(ViewerProjectStatusUpdate::Unavailable(id)) => {
                self.statuses.entry(id).or_default().stale = true;
            }
        }
    }

    fn has_more(&self, direction: Direction) -> bool {
        self.page.as_ref().is_some_and(|page| match direction {
            Direction::Backward => page.count_before() > 0,
            Direction::Forward => {
                let shown = u32::try_from(page.projects().len()).unwrap_or(u32::MAX);
                page.count_before().saturating_add(shown) < page.total()
            }
        })
    }

    fn step(&mut self, direction: Direction, amount: usize) {
        let count = self.projects().len();
        if count == 0 {
            return;
        }
        let target = match direction {
            Direction::Forward => self
                .selected
                .checked_add(amount)
                .filter(|next| *next < count),
            Direction::Backward => self.selected.checked_sub(amount),
        };
        match target {
            Some(target) => self.selected = target,
            None if self.has_more(direction) => self.load_beside(direction),
            None => {
                self.selected = match direction {
                    Direction::Forward => count - 1,
                    Direction::Backward => 0,
                };
            }
        }
    }

    fn load_beside(&mut self, direction: Direction) {
        let projects = self.projects();
        let (cursor, landing) = match direction {
            Direction::Forward => (
                projects
                    .last()
                    .map(|project| ViewerProjectsCursor::After(project.id.clone())),
                Landing::First,
            ),
            Direction::Backward => (
                projects
                    .first()
                    .map(|project| ViewerProjectsCursor::Before(project.id.clone())),
                Landing::Last,
            ),
        };
        if let Some(cursor) = cursor {
            self.landing = landing;
            self.page_wanted = Some(cursor);
        }
    }

    fn jump(&mut self, direction: Direction) {
        if self.has_more(direction) {
            (self.landing, self.page_wanted) = match direction {
                Direction::Backward => (Landing::First, Some(ViewerProjectsCursor::First)),
                Direction::Forward => (Landing::Last, Some(ViewerProjectsCursor::Last)),
            };
        } else {
            self.selected = match direction {
                Direction::Backward => 0,
                Direction::Forward => self.projects().len().saturating_sub(1),
            };
        }
    }

    fn select_row(&mut self, index: usize) {
        if index < self.projects().len() {
            self.selected = index;
        }
    }

    pub fn key(
        &mut self,
        key: KeyEvent,
        keybindings: &TuiKeybindings,
        settings: Option<&ViewerUserSettings>,
        help_text: &str,
    ) -> ProjectsCommand {
        match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::List => {
                let action = keys::chord(key)
                    .and_then(|chord| keybindings.action(TuiKeybindingScope::Projects, chord));
                action.map_or(ProjectsCommand::None, |action| self.act(action, settings))
            }
            Mode::Help { offset } => {
                self.help_key(key, keybindings, offset, help_text);
                ProjectsCommand::None
            }
            Mode::Editor(mut editor) => {
                let outcome = editor.key(key, settings);
                self.editor_outcome(editor, outcome)
            }
            Mode::Push(dialog) => {
                let action = keys::chord(key)
                    .and_then(|chord| keybindings.action(TuiKeybindingScope::Dialog, chord));
                match action {
                    Some(TuiKeybindingAction::ConfirmPush) => {
                        self.choose_push(dialog.payload, DialogChoice::Confirm)
                    }
                    Some(TuiKeybindingAction::CancelPush) => {
                        self.choose_push(dialog.payload, DialogChoice::Cancel)
                    }
                    _ => {
                        self.mode = Mode::Push(dialog);
                        ProjectsCommand::None
                    }
                }
            }
        }
    }

    fn editor_outcome(&mut self, editor: ProjectEditor, outcome: EditorOutcome) -> ProjectsCommand {
        match outcome {
            EditorOutcome::Editing => {
                self.mode = Mode::Editor(editor);
                ProjectsCommand::None
            }
            EditorOutcome::Closed => ProjectsCommand::None,
            EditorOutcome::Save(save) => {
                self.mode = Mode::Editor(editor);
                ProjectsCommand::Save(save)
            }
        }
    }

    fn help_key(&mut self, key: KeyEvent, keybindings: &TuiKeybindings, offset: u16, text: &str) {
        let page = self.page_layout.body.height.saturating_sub(2).max(1);
        let offset = match keys::chord(key)
            .and_then(|chord| keybindings.action(TuiKeybindingScope::Help, chord))
        {
            Some(
                TuiKeybindingAction::Help | TuiKeybindingAction::Quit | TuiKeybindingAction::Select,
            ) => return,
            Some(TuiKeybindingAction::MoveDown) => offset.saturating_add(1),
            Some(TuiKeybindingAction::MoveUp) => offset.saturating_sub(1),
            Some(TuiKeybindingAction::PageDown) => offset.saturating_add(page),
            Some(TuiKeybindingAction::PageUp) => offset.saturating_sub(page),
            _ => offset,
        };
        self.mode = Mode::Help {
            offset: offset.min(chrome::help_offset_max(text, self.page_layout.body)),
        };
    }

    fn choose_push(&mut self, start: PushStart, choice: DialogChoice) -> ProjectsCommand {
        match choice {
            DialogChoice::Confirm => ProjectsCommand::StartPush(self.push_started(start)),
            DialogChoice::Cancel => {
                self.status.clear();
                ProjectsCommand::None
            }
        }
    }

    fn act(
        &mut self,
        action: TuiKeybindingAction,
        settings: Option<&ViewerUserSettings>,
    ) -> ProjectsCommand {
        let half_page = (self.visible_rows() / 2).max(1);
        match action {
            TuiKeybindingAction::MoveUp => self.step(Direction::Backward, 1),
            TuiKeybindingAction::MoveDown => self.step(Direction::Forward, 1),
            TuiKeybindingAction::HalfPageUp => self.step(Direction::Backward, half_page),
            TuiKeybindingAction::HalfPageDown => self.step(Direction::Forward, half_page),
            TuiKeybindingAction::PageUp => self.step(Direction::Backward, self.visible_rows()),
            TuiKeybindingAction::PageDown => self.step(Direction::Forward, self.visible_rows()),
            TuiKeybindingAction::GoToStart => self.jump(Direction::Backward),
            TuiKeybindingAction::GoToEnd => self.jump(Direction::Forward),
            TuiKeybindingAction::Select => return self.open(),
            TuiKeybindingAction::Push => return self.push(),
            TuiKeybindingAction::EditProject => self.edit(settings),
            TuiKeybindingAction::ToggleProjectPaused => return self.toggle_paused(),
            TuiKeybindingAction::FilterProjects => self.cycle_filter(),
            TuiKeybindingAction::ToggleProjectScope => self.toggle_scope(),
            TuiKeybindingAction::SortProjects => return self.cycle_sort(),
            TuiKeybindingAction::Refresh => {
                self.status.clear();
                self.refresh();
            }
            TuiKeybindingAction::OpenOverview => return ProjectsCommand::Show(View::Overview),
            TuiKeybindingAction::OpenSettings => return ProjectsCommand::Show(View::Settings),
            TuiKeybindingAction::Help => self.mode = Mode::Help { offset: 0 },
            TuiKeybindingAction::Quit => return ProjectsCommand::Close,
            _ => {}
        }
        ProjectsCommand::None
    }

    fn visible_rows(&self) -> usize {
        usize::from(self.list.height / render::ROW_HEIGHT).max(1)
    }

    fn open(&mut self) -> ProjectsCommand {
        let Some(project) = self.selected_project().cloned() else {
            return ProjectsCommand::None;
        };
        let record = self.statuses.get(&project.id);
        let known = record.is_some_and(|record| record.value.is_some());
        let row = rows::row(record, |_| String::new());
        if known && !row.can_open {
            self.status = format!(
                "{} cannot show a diff: {}",
                project.name,
                if row.warning.is_empty() {
                    row.review
                } else {
                    row.warning
                }
            );
            return ProjectsCommand::None;
        }
        ProjectsCommand::Open(project)
    }

    fn push(&mut self) -> ProjectsCommand {
        let Some(project) = self.selected_project().cloned() else {
            return ProjectsCommand::None;
        };
        let row = rows::row(self.statuses.get(&project.id), |_| String::new());
        if row.can_push {
            "Checking push…".clone_into(&mut self.status);
            return ProjectsCommand::Push(project);
        }
        self.status = format!(
            "{} has nothing to push{}",
            project.name,
            if row.warning.is_empty() {
                String::new()
            } else {
                format!(": {}", row.warning)
            }
        );
        ProjectsCommand::None
    }

    fn edit(&mut self, settings: Option<&ViewerUserSettings>) {
        if let Some(project) = self.selected_project().cloned() {
            self.status.clear();
            self.mode = Mode::Editor(ProjectEditor::new(project, settings));
        }
    }

    fn toggle_paused(&mut self) -> ProjectsCommand {
        let Some(project) = self.selected_project() else {
            return ProjectsCommand::None;
        };
        let status = if rows::is_paused(project) {
            ProjectStatus::Active
        } else {
            ProjectStatus::Paused
        };
        ProjectsCommand::SetStatus(SetViewerProjectStatus {
            project_id: project.id.clone(),
            status,
        })
    }

    fn cycle_filter(&mut self) {
        self.filter = match self.filter {
            ProjectStatusFilter::Active => ProjectStatusFilter::Paused,
            ProjectStatusFilter::Paused => ProjectStatusFilter::All,
            ProjectStatusFilter::All => ProjectStatusFilter::Active,
        };
        self.status = format!(
            "Showing {} projects",
            filter_name(self.filter).to_lowercase()
        );
        self.reload_from_start();
    }

    fn toggle_scope(&mut self) {
        let (scope, status) = match self.scope {
            ProjectScopeFilter::DefaultScope | ProjectScopeFilter::DefaultScopeOnly => {
                (ProjectScopeFilter::All, "Showing every project")
            }
            ProjectScopeFilter::All => (
                ProjectScopeFilter::DefaultScope,
                "Showing the default project scope",
            ),
        };
        self.scope = scope;
        status.clone_into(&mut self.status);
        self.reload_from_start();
    }

    fn cycle_sort(&mut self) -> ProjectsCommand {
        self.sort = match self.sort {
            ProjectsSort::Changes => ProjectsSort::Name,
            ProjectsSort::Name => ProjectsSort::Branch,
            ProjectsSort::Branch => ProjectsSort::ChangesAscending,
            ProjectsSort::ChangesAscending => ProjectsSort::NameDescending,
            ProjectsSort::NameDescending => ProjectsSort::BranchDescending,
            ProjectsSort::BranchDescending => ProjectsSort::Changes,
        };
        self.status = format!("Sorted by {}", sort_name(self.sort));
        self.reload_from_start();
        ProjectsCommand::SaveSort(self.sort)
    }

    /// Whether a push confirmation is open, so another review must wait for it.
    pub const fn reviewing_push(&self) -> bool {
        matches!(self.mode, Mode::Push(_))
    }

    /// Opens the confirmation, or starts at once when the preference skips it.
    pub fn review_push(&mut self, review: PushReview) -> Option<PushStart> {
        let start = review.start();
        if review.preview.no_confirmation {
            return Some(self.push_started(start));
        }
        self.status.clear();
        self.mode = Mode::Push(PushDialog::new(
            start,
            review.confirmation,
            push::CONFIRM_NAME,
        ));
        None
    }

    pub fn push_started(&mut self, start: PushStart) -> PushStart {
        self.status = push::started_text(start.commits);
        self.push_progress.start(&start);
        start
    }

    /// Reports how push `id` ended.
    pub fn push_finished(&mut self, id: PushId, status: String) {
        self.push_progress.finish(id);
        self.status = status;
    }

    /// Follows statuses again and rereads the page once a push lands.
    pub fn push_landed(&mut self) {
        self.statuses_followed = false;
        self.refresh();
    }

    pub fn status_saved(
        &mut self,
        result: anyhow::Result<()>,
        request: &SetViewerProjectStatus,
        describe_failure: fn(&anyhow::Error) -> String,
    ) {
        let name = self
            .projects()
            .iter()
            .find(|project| project.id == request.project_id)
            .map_or_else(
                || request.project_id.to_string(),
                |project| project.name.to_string(),
            );
        self.status = match result {
            Ok(()) => {
                self.refresh();
                match request.status {
                    ProjectStatus::Paused => format!("Paused {name}"),
                    ProjectStatus::Active => format!("Resumed {name}"),
                }
            }
            Err(error) => describe_failure(&error),
        };
    }

    pub fn project_saved(
        &mut self,
        result: anyhow::Result<()>,
        name: &ProjectName,
        describe_failure: fn(&anyhow::Error) -> String,
    ) {
        match result {
            Ok(()) => {
                self.mode = Mode::List;
                self.status = format!("Saved {name}");
                self.refresh();
            }
            Err(error) => {
                if let Mode::Editor(editor) = &mut self.mode {
                    editor.failed(describe_failure(&error));
                } else {
                    self.status = describe_failure(&error);
                }
            }
        }
    }

    pub fn mouse(
        &mut self,
        mouse: MouseEvent,
        settings: Option<&ViewerUserSettings>,
        help_text: &str,
    ) -> ProjectsCommand {
        let target = self.target_at(mouse.column, mouse.row);
        self.hover = target.filter(|target| {
            matches!(
                target,
                Target::Control(_) | Target::Dialog(_) | Target::Editor(_)
            )
        });
        let clicked = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
        match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::Editor(mut editor) => {
                let outcome = match target {
                    Some(Target::Editor(target)) if clicked => editor.click(target, settings),
                    _ => EditorOutcome::Editing,
                };
                self.editor_outcome(editor, outcome)
            }
            Mode::Push(dialog) => match target {
                Some(Target::Dialog(choice)) if clicked => self.choose_push(dialog.payload, choice),
                _ => {
                    self.mode = Mode::Push(dialog);
                    ProjectsCommand::None
                }
            },
            Mode::Help { offset } => {
                let direction = match mouse.kind {
                    MouseEventKind::ScrollDown => Direction::Forward,
                    MouseEventKind::ScrollUp => Direction::Backward,
                    _ => {
                        self.mode = Mode::Help { offset };
                        return ProjectsCommand::None;
                    }
                };
                let offset =
                    u16::try_from(direction.step(usize::from(offset), 1)).unwrap_or(u16::MAX);
                self.mode = Mode::Help {
                    offset: offset.min(chrome::help_offset_max(help_text, self.page_layout.body)),
                };
                ProjectsCommand::None
            }
            Mode::List => self.list_mouse(mouse, target, settings),
        }
    }

    fn list_mouse(
        &mut self,
        mouse: MouseEvent,
        target: Option<Target>,
        settings: Option<&ViewerUserSettings>,
    ) -> ProjectsCommand {
        match (mouse.kind, target) {
            (MouseEventKind::Down(MouseButton::Left), Some(Target::Control(control))) => {
                self.act(control.action, settings)
            }
            (MouseEventKind::Down(MouseButton::Left), Some(Target::Row(index))) => {
                if index == self.selected {
                    self.open()
                } else {
                    self.select_row(index);
                    ProjectsCommand::None
                }
            }
            (MouseEventKind::ScrollDown, _) => {
                self.step(Direction::Forward, WHEEL_STEP_ROWS);
                ProjectsCommand::None
            }
            (MouseEventKind::ScrollUp, _) => {
                self.step(Direction::Backward, WHEEL_STEP_ROWS);
                ProjectsCommand::None
            }
            _ => ProjectsCommand::None,
        }
    }

    fn target_at(&self, column: u16, row: u16) -> Option<Target> {
        self.targets
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains((column, row).into()))
            .map(|(_, target)| *target)
    }
}

pub(super) const fn filter_name(filter: ProjectStatusFilter) -> &'static str {
    match filter {
        ProjectStatusFilter::Active => "Active",
        ProjectStatusFilter::Paused => "Paused",
        ProjectStatusFilter::All => "All",
    }
}

pub(super) const fn sort_name(sort: ProjectsSort) -> &'static str {
    match sort {
        ProjectsSort::Changes => "most changes",
        ProjectsSort::Name => "name, A to Z",
        ProjectsSort::Branch => "branch, A to Z",
        ProjectsSort::ChangesAscending => "fewest changes",
        ProjectsSort::NameDescending => "name, Z to A",
        ProjectsSort::BranchDescending => "branch, Z to A",
    }
}
