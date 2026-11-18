//! The base screen: each comparison's commits beside the files the highlighted row changes.

mod history;
pub(crate) mod pending;
mod render;
mod rows;
pub(crate) mod section;
#[cfg(test)]
pub(crate) mod tests;

use std::{cmp::Reverse, path::PathBuf};

use gtl_models::{
    diffs::{CommitId, CommitTimeRange},
    projects::scope::ProjectScopeFilter,
    settings::{DiffFilesSort, ProjectsSort},
    tui_keybindings::{TuiKeybindingAction, TuiKeybindingScope, TuiKeybindings},
};
use gtl_wire::{
    terminal_diff::{
        ReadTerminalDiff, TerminalChanges,
        overview::{ReadTerminalOverview, TerminalLineChanges, TerminalOverview},
    },
    viewer::{
        commit_search::{SearchViewerCommits, ViewerCommitSearchResult, ViewerCommitSearchScope},
        push::CreateViewerPush,
    },
};
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
    text::Line,
};

pub(super) use self::render::draw;
use self::{
    history::OverviewHistory,
    pending::{ListingRequest, ListingState, PendingProjects, Pin, ProjectListing},
    rows::{OverviewRow, RowFiles, RowKey},
    section::{ReadId, Section, SectionContent, SectionSource, SectionState},
};
use super::{
    browser::{BrowserGeometry, ListBrowser},
    chrome::{self, Page},
    dialog::DialogChoice,
    help, keys,
    motion::Direction,
    push::{self, PushDialog, PushId, PushLanding, PushReview, PushStart},
    screen::{Panel, ScreenExit, Target},
    views::View,
};

const WHEEL_STEP_ROWS: usize = 1;
/// Section reads that run at once, matching the server's bound on concurrent overview reads.
pub(super) const SECTION_READS_MAX: usize = 4;
/// Enough for a few commits or a short rebase; a change that never settles then reports failure.
pub(super) const SECTION_READ_RACES_MAX: u8 = 3;
pub(super) const ONLY_ONE_COMPARISON: &str = "Only one comparison";

pub(super) enum OverviewCommand {
    None,
    Show(View),
    Close,
    OpenDiff(DiffOpening),
    Push(CreateViewerPush),
    StartPush(PushStart),
    /// Read projects and sections again, unless that would discard a running push's section.
    Refresh,
    /// Switch between the default project scope and every project, under the same condition.
    ToggleScope,
}

/// What the diff screen opens: `request` scopes it to the highlighted row's changes, `file`
/// names the one file to show, or none for every file, and `section` is the row's section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DiffOpening {
    pub request: ReadTerminalDiff,
    pub file: Option<String>,
    pub section: SectionSource,
}

/// A section read the runtime should start: `comparison` is what it reads for `source`'s section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SectionRead {
    pub id: ReadId,
    pub source: SectionSource,
    pub comparison: SectionSource,
}

/// A history result's files the runtime should read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HistoryFilesRead {
    pub id: CommitId,
    pub request: ReadTerminalOverview,
}

pub(super) struct SectionLoaded {
    pub read: SectionRead,
    pub result: anyhow::Result<SectionContent>,
}

enum Mode {
    List,
    Filter(Panel),
    Help { offset: u16 },
    Push(Box<PushDialog>),
}

/// A files panel entry: a listed file by its index in the row's list, or the count left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileEntry {
    File(usize),
    Unlisted(u64),
}

/// One frame's regions: the panels side by side, stacked, or the focused one under a heading.
#[derive(Default)]
struct PanelLayout {
    page: Page,
    commits: Option<BrowserGeometry>,
    files: Option<BrowserGeometry>,
    headings: Vec<(Panel, Rect)>,
}

/// Styled rows wrapped for one width, rebuilt only when the width or their content changes.
#[derive(Default)]
struct WrappedLines {
    width: u16,
    current: bool,
    items: Vec<Vec<Line<'static>>>,
}

impl WrappedLines {
    fn invalidate(&mut self) {
        self.current = false;
    }

    fn height(&self, item: usize) -> usize {
        self.items.get(item).map_or(1, Vec::len)
    }
}

pub(super) struct Overview {
    /// The pinned section first, when there is one, then each listed project's.
    sections: Vec<Section>,
    /// Every managed project with pending work; absent for an explicit comparison, which is the
    /// only section.
    pending: Option<PendingProjects>,
    read_next: ReadId,
    /// Reads started and not yet returned, including reads of sections no longer shown.
    reads_in_flight: usize,
    history: Option<OverviewHistory>,
    rows: Vec<OverviewRow>,
    rows_stale: bool,
    commits: ListBrowser<usize>,
    files: ListBrowser<usize>,
    file_entries: Vec<FileEntry>,
    /// The highlighted row as of the last settle, whose files the files panel lists.
    highlight: Option<RowKey>,
    /// The highlighted file as of the last settle, which the next file list keeps.
    file_path: Option<String>,
    files_stale: bool,
    files_sort: DiffFilesSort,
    focus: Panel,
    mode: Mode,
    pub status: String,
    pub push_progress: push::PushProgress,
    pub exit: ScreenExit,
    pub hover: Option<Target>,
    layout: PanelLayout,
    targets: Vec<(Rect, Target)>,
    row_lines: WrappedLines,
    file_lines: WrappedLines,
}

/// Orders files as the viewer's Files panel does: the server's path order, or most added plus
/// removed lines first with ties in path order; the unlisted count comes last.
fn file_entries(list: &section::FileList, sort: DiffFilesSort) -> Vec<FileEntry> {
    let mut order = (0..list.files().len()).collect::<Vec<_>>();
    if sort == DiffFilesSort::Changes {
        order.sort_by_key(|&index| (Reverse(changed_lines(list.files()[index].lines)), index));
    }
    let mut entries = order.into_iter().map(FileEntry::File).collect::<Vec<_>>();
    if list.unlisted() > 0 {
        entries.push(FileEntry::Unlisted(list.unlisted()));
    }
    entries
}

const fn changed_lines(lines: TerminalLineChanges) -> u64 {
    lines
        .added()
        .value()
        .saturating_add(lines.removed().value())
}

impl Overview {
    /// One explicit comparison as the only section.
    pub fn comparison(source: SectionSource, files_sort: DiffFilesSort) -> Self {
        Self::new(vec![Section::new(source, None)], None, files_sort)
    }

    /// A section per managed project with pending work in `scope`, after `pin`'s.
    pub fn pending(
        pin: Option<SectionSource>,
        scope: ProjectScopeFilter,
        sort: ProjectsSort,
        files_sort: DiffFilesSort,
    ) -> Self {
        let pin = pin.map(|source| Pin {
            source,
            label: None,
        });
        let sections = pin
            .iter()
            .map(|pin| Section::new(pin.source.clone(), None))
            .collect();
        Self::new(
            sections,
            Some(PendingProjects::new(scope, sort, pin)),
            files_sort,
        )
    }

    fn new(
        sections: Vec<Section>,
        pending: Option<PendingProjects>,
        files_sort: DiffFilesSort,
    ) -> Self {
        let mut overview = Self {
            sections,
            pending,
            read_next: 0,
            reads_in_flight: 0,
            history: None,
            rows: Vec::new(),
            rows_stale: true,
            commits: ListBrowser::default(),
            files: ListBrowser::default(),
            file_entries: Vec::new(),
            highlight: None,
            file_path: None,
            files_stale: true,
            files_sort,
            focus: Panel::Commits,
            mode: Mode::List,
            status: String::new(),
            push_progress: push::PushProgress::default(),
            exit: ScreenExit::Quit,
            hover: None,
            layout: PanelLayout::default(),
            targets: Vec::new(),
            row_lines: WrappedLines::default(),
            file_lines: WrappedLines::default(),
        };
        overview.settle();
        overview
    }

    pub const fn files_sort(&self) -> DiffFilesSort {
        self.files_sort
    }

    /// Shows a sort chosen elsewhere, such as in the diff or Settings.
    pub fn set_files_sort(&mut self, sort: DiffFilesSort) {
        if sort != self.files_sort {
            self.files_sort = sort;
            self.files_stale = true;
            self.settle();
        }
    }

    /// Rebuilds styled rows after the theme changes.
    pub fn restyle(&mut self) {
        self.row_lines.invalidate();
        self.file_lines.invalidate();
    }

    /// Lists projects and reads every section again, keeping the shown content and highlight
    /// meanwhile.
    pub fn refresh(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.listing_wanted = true;
        }
        for section in &mut self.sections {
            section.wanted = true;
        }
    }

    /// Lists the other project scope: the default one or every project.
    pub fn toggle_scope(&mut self) {
        let Some(pending) = &mut self.pending else {
            ONLY_ONE_COMPARISON.clone_into(&mut self.status);
            return;
        };
        let (scope, status) = match pending.scope {
            ProjectScopeFilter::DefaultScope | ProjectScopeFilter::DefaultScopeOnly => {
                (ProjectScopeFilter::All, "Listing every project")
            }
            ProjectScopeFilter::All => (
                ProjectScopeFilter::DefaultScope,
                "Listing the default project scope",
            ),
        };
        pending.scope = scope;
        pending.listing_wanted = true;
        status.clone_into(&mut self.status);
    }

    /// Uses the saved projects order from the next listing on.
    pub fn set_projects_sort(&mut self, sort: ProjectsSort) {
        if let Some(pending) = &mut self.pending {
            pending.sort = sort;
        }
    }

    /// Shows `source` first and highlights its header, listing projects in `scope` when the
    /// Overview showed an explicit comparison; it is read unless it already loaded.
    pub fn pin(
        &mut self,
        source: SectionSource,
        label: Option<String>,
        scope: ProjectScopeFilter,
        sort: ProjectsSort,
    ) {
        let pinned = source.clone();
        let pin = Pin { source, label };
        if let Some(pending) = &mut self.pending {
            pending.pin = Some(pin);
        } else {
            self.sections.clear();
            self.history = None;
            self.pending = Some(PendingProjects::new(scope, sort, Some(pin)));
        }
        self.status.clear();
        self.arrange();
        if let Some(index) = self
            .sections
            .iter()
            .position(|section| section.source == pinned)
        {
            self.select_section_header(index);
        }
    }

    /// Takes the listing the runtime should read, replacing any it is still reading.
    pub fn take_listing_request(&mut self) -> Option<ListingRequest> {
        let pending = self.pending.as_mut()?;
        if !std::mem::take(&mut pending.listing_wanted) {
            return None;
        }
        pending.listing_running = true;
        Some(ListingRequest {
            scope: pending.scope,
            sort: pending.sort,
        })
    }

    /// Shows the listed projects' sections; a failed listing keeps the shown ones.
    pub fn listing_loaded(&mut self, result: Result<ProjectListing, String>) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        pending.listing_running = false;
        pending.listing = match result {
            Ok(listing) => ListingState::Listed(listing),
            Err(message) => ListingState::Failed(message),
        };
        self.arrange();
        self.settle();
    }

    /// Orders the sections as the pin and listing ask, keeping each shown one's content.
    /// Listed projects wait for the pin's first read, which tells whether one of them is it.
    fn arrange(&mut self) {
        let Some(pending) = &self.pending else {
            return;
        };
        let pin = pending.pin.as_ref();
        let pin_section = pin.and_then(|pin| {
            self.sections
                .iter()
                .find(|section| section.source == pin.source)
        });
        let pin_unresolved = pin.is_some()
            && pin_section.is_none_or(|section| matches!(section.state, SectionState::Loading));
        let arranged = match pending.listed() {
            Some(listing) if !pin_unresolved => {
                pending::arrangement(pin, pin_section.and_then(Section::repository), listing)
            }
            _ => pin
                .map(|pin| (pin.source.clone(), pin.label.clone()))
                .into_iter()
                .chain(
                    self.sections
                        .iter()
                        .filter(|section| pin.is_none_or(|pin| section.source != pin.source))
                        .map(|section| (section.source.clone(), section.label.clone())),
                )
                .collect(),
        };
        let history = self
            .history
            .as_ref()
            .and_then(|history| self.sections.get(history.section))
            .map(|section| section.source.clone());
        let mut shown = std::mem::take(&mut self.sections);
        self.sections = arranged
            .into_iter()
            .map(|(source, label)| {
                match shown.iter().position(|section| section.source == source) {
                    Some(index) => {
                        let mut section = shown.swap_remove(index);
                        section.label = label.or(section.label);
                        section
                    }
                    None => Section::new(source, label),
                }
            })
            .collect();
        let history_section = history.and_then(|source| {
            self.sections
                .iter()
                .position(|section| section.source == source)
        });
        match (&mut self.history, history_section) {
            (Some(history), Some(section)) => history.section = section,
            (history, _) => *history = None,
        }
        self.rows_stale = true;
        self.files_stale = true;
    }

    /// Takes the next section read the runtime should start, at most [`SECTION_READS_MAX`] at
    /// once, in section order.
    pub fn take_read_request(&mut self) -> Option<SectionRead> {
        if self.reads_in_flight >= SECTION_READS_MAX {
            return None;
        }
        let section = self
            .sections
            .iter_mut()
            .find(|section| section.wanted && section.reading.is_none())?;
        section.wanted = false;
        let id = self.read_next;
        self.read_next += 1;
        section.reading = Some(id);
        self.reads_in_flight += 1;
        Some(SectionRead {
            id,
            source: section.source.clone(),
            comparison: section.comparison().clone(),
        })
    }

    /// Counts `read` as returned and finds the section it still applies to.
    fn read_returned(&mut self, read: &SectionRead) -> Option<usize> {
        self.reads_in_flight = self.reads_in_flight.saturating_sub(1);
        let index = self
            .sections
            .iter()
            .position(|section| section.reading == Some(read.id))?;
        self.sections[index].reading = None;
        Some(index)
    }

    /// Reads `read`'s section again when the repository changed during it, keeping what the
    /// section shows and compares, since the read says nothing about either. Reports `false`
    /// without applying `read` once the section has raced too many times in a row.
    pub fn read_raced_a_change(&mut self, read: &SectionRead) -> bool {
        let exhausted = self.sections.iter().any(|section| {
            section.reading == Some(read.id) && section.raced_reads >= SECTION_READ_RACES_MAX
        });
        if exhausted {
            return false;
        }
        if let Some(index) = self.read_returned(read) {
            let section = &mut self.sections[index];
            section.raced_reads += 1;
            section.wanted = true;
        }
        true
    }

    /// Whether any section shows its content rather than loading or a failure.
    pub fn has_section_content(&self) -> bool {
        self.sections
            .iter()
            .any(|section| section.content().is_some())
    }

    /// Applies `read`, ignoring one for a section this overview no longer shows or read again.
    pub fn section_loaded(&mut self, read: &SectionRead, result: Result<SectionContent, String>) {
        let Some(index) = self.read_returned(read) else {
            return;
        };
        let section = &mut self.sections[index];
        section.raced_reads = 0;
        if !section.keeps_comparison(&read.comparison, &result) {
            return;
        }
        let first = matches!(section.state, SectionState::Loading);
        section.state = match result {
            Ok(content) => SectionState::Loaded(Box::new(content)),
            Err(message) => SectionState::Failed(message),
        };
        if let Some(history) = &self.history
            && history.section == index
            && self.sections[index].content().is_none()
        {
            self.history = None;
        }
        self.rows_stale = true;
        self.files_stale = true;
        if first && self.pinned(index) {
            self.arrange();
        }
        self.settle();
    }

    /// Drops the pin when `read` finds its directory outside any repository, reporting whether
    /// `read` was the pin's.
    pub fn pin_outside_repository(&mut self, read: &SectionRead) -> bool {
        let pins = self
            .pending
            .as_ref()
            .and_then(|pending| pending.pin.as_ref())
            .is_some_and(|pin| pin.source == read.source);
        if !pins {
            return false;
        }
        if let Some(pending) = &mut self.pending {
            pending.pin = None;
        }
        if let Some(index) = self.read_returned(read) {
            self.sections.remove(index);
            self.history = None;
        }
        self.arrange();
        self.settle();
        true
    }

    fn pinned(&self, index: usize) -> bool {
        self.pending
            .as_ref()
            .and_then(|pending| pending.pin.as_ref())
            .zip(self.sections.get(index))
            .is_some_and(|(pin, section)| pin.source == section.source)
    }

    /// Highlights `index`'s header in the commits panel, leaving any all-commits search.
    fn select_section_header(&mut self, index: usize) {
        let Some(section) = self.sections.get(index) else {
            return;
        };
        self.highlight = Some(RowKey::Header(section.source.clone()));
        self.history = None;
        self.focus = Panel::Commits;
        self.rows_stale = true;
        self.files_stale = true;
        self.settle();
    }

    /// Highlights the previous or next section's header, wrapping at both ends.
    fn step_section(&mut self, direction: Direction) -> Result<usize, &'static str> {
        if self.pending.is_none() {
            return Err(ONLY_ONE_COMPARISON);
        }
        let count = self.sections.len();
        if count == 0 {
            return Err("No project has pending work");
        }
        let current = self.row().map_or(0, OverviewRow::section);
        let target = match direction {
            Direction::Forward => (current + 1) % count,
            Direction::Backward => (current + count - 1) % count,
        };
        self.select_section_header(target);
        Ok(target)
    }

    /// The whole comparison of the previous or next section, which the highlight moves to; one
    /// file opens its first file in the files order.
    pub fn project_diff(
        &mut self,
        direction: Direction,
        one_file: bool,
    ) -> Result<DiffOpening, &'static str> {
        let index = self.step_section(direction)?;
        let section = &self.sections[index];
        Ok(DiffOpening {
            request: section
                .comparison()
                .diff_request(TerminalChanges::Comparison),
            file: one_file
                .then(|| section.first_file(self.files_sort))
                .flatten(),
            section: section.source.clone(),
        })
    }

    fn row(&self) -> Option<OverviewRow> {
        self.commits
            .selected_item()
            .and_then(|index| self.rows.get(index).copied())
    }

    fn row_key(&self) -> Option<RowKey> {
        self.row()
            .map(|row| rows::key(row, &self.sections, self.history.as_ref()))
    }

    fn highlighted_section(&self) -> Option<&Section> {
        self.sections
            .get(self.row().map_or(0, OverviewRow::section))
    }

    fn row_files(&self) -> RowFiles<'_> {
        self.row().map_or(RowFiles::Unavailable, |row| {
            rows::files(row, &self.sections, self.history.as_ref())
        })
    }

    /// Brings rows and the files panel up to date with the sections and the highlight.
    fn settle(&mut self) {
        if self.rows_stale {
            self.rebuild_rows();
        }
        if self.files_stale || self.row_key() != self.highlight {
            self.rebuild_files();
        }
        self.file_path = self.selected_file().map(|file| file.path.clone());
    }

    /// Rebuilds rows, keeping the highlight on the last settled row while it survives, else on
    /// its section's header.
    fn rebuild_rows(&mut self) {
        let kept = self.highlight.clone();
        self.rows_stale = false;
        self.rows = rows::build(&self.sections, self.commits.filter(), self.history.as_ref());
        self.commits.set_matches((0..self.rows.len()).collect());
        let position = kept.and_then(|kept| {
            let keys = self
                .rows
                .iter()
                .map(|row| rows::key(*row, &self.sections, self.history.as_ref()))
                .collect::<Vec<_>>();
            let header = RowKey::Header(kept.section().clone());
            keys.iter()
                .position(|key| *key == kept)
                .or_else(|| keys.iter().position(|key| *key == header))
        });
        match position {
            Some(position) => self.commits.select_item(Some(position)),
            None => self.commits.clamp_selection(),
        }
        self.row_lines.invalidate();
    }

    fn rebuild_files(&mut self) {
        let kept = self.file_path.take();
        self.highlight = self.row_key();
        self.files_stale = false;
        self.file_entries = match self.row_files() {
            RowFiles::Listed(list) => file_entries(list, self.files_sort),
            RowFiles::Loading | RowFiles::Failed(_) | RowFiles::Unavailable => Vec::new(),
        };
        self.refilter_files();
        let kept = kept.and_then(|path| {
            self.file_entries.iter().position(|entry| {
                self.entry_file(*entry)
                    .is_some_and(|file| file.path == path)
            })
        });
        self.files.select_item(kept);
        self.file_lines.invalidate();
    }

    fn refilter_files(&mut self) {
        let filter = self.files.filter().to_lowercase();
        let matches = self
            .file_entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| match self.entry_file(**entry) {
                Some(file) => filter.is_empty() || file.path.to_lowercase().contains(&filter),
                None => filter.is_empty(),
            })
            .map(|(index, _)| index)
            .collect();
        self.files.set_matches(matches);
    }

    fn entry_file(&self, entry: FileEntry) -> Option<&section::ChangedFile> {
        let FileEntry::File(index) = entry else {
            return None;
        };
        match self.row_files() {
            RowFiles::Listed(list) => list.files().get(index),
            RowFiles::Loading | RowFiles::Failed(_) | RowFiles::Unavailable => None,
        }
    }

    fn selected_file(&self) -> Option<&section::ChangedFile> {
        self.files
            .selected_item()
            .and_then(|index| self.file_entries.get(index).copied())
            .and_then(|entry| self.entry_file(entry))
    }

    /// The diff of the highlighted row, showing only the highlighted file when `at_file`.
    fn diff_opening(&mut self, at_file: bool) -> OverviewCommand {
        let Some(row) = self.row() else {
            return OverviewCommand::None;
        };
        let file = if at_file {
            match self.selected_file() {
                Some(file) => Some(file.path.clone()),
                None => return OverviewCommand::None,
            }
        } else {
            None
        };
        let Some(request) = rows::diff_request(row, &self.sections, self.history.as_ref()) else {
            return OverviewCommand::None;
        };
        let section = self.sections[row.section()].source.clone();
        OverviewCommand::OpenDiff(DiffOpening {
            request,
            file,
            section,
        })
    }

    /// Pushes the highlighted commit, or the newest listed one from the section header.
    fn push_request(&self, keybindings: &TuiKeybindings) -> Result<CreateViewerPush, String> {
        let row = self.row().ok_or("Nothing to push")?;
        let section = &self.sections[row.section()];
        if matches!(section.source, SectionSource::Text { .. }) {
            return Err("Text and remote diffs cannot push".into());
        }
        let content = section
            .content()
            .ok_or("The comparison has not loaded yet")?;
        let commit = match row {
            OverviewRow::Uncommitted { .. } => {
                return Err("Uncommitted changes cannot push; highlight a commit".into());
            }
            OverviewRow::Commit { .. } | OverviewRow::History { .. } => {
                rows::commit(row, &self.sections, self.history.as_ref())
            }
            OverviewRow::Header { .. }
            | OverviewRow::MoreCommits { .. }
            | OverviewRow::Notice { .. } => content.commits.first().map(|commit| &commit.summary),
        }
        .ok_or("This comparison shows no commits to push")?;
        let checkout = content.checkout.clone().ok_or_else(|| {
            format!(
                "No branch is checked out; {}",
                help::refresh_hint(keybindings)
            )
        })?;
        Ok(CreateViewerPush::Terminal {
            checkout,
            commit: commit.id.clone(),
        })
    }

    pub fn key(
        &mut self,
        key: KeyEvent,
        keybindings: &TuiKeybindings,
        help_text: &str,
    ) -> OverviewCommand {
        let command = match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::List => keys::chord(key)
                .and_then(|chord| keybindings.action(TuiKeybindingScope::Overview, chord))
                .map_or(OverviewCommand::None, |action| {
                    self.act(action, keybindings)
                }),
            Mode::Filter(panel) => {
                self.filter_key(panel, key);
                OverviewCommand::None
            }
            Mode::Help { offset } => {
                self.help_key(key, keybindings, offset, help_text);
                OverviewCommand::None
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
                        OverviewCommand::None
                    }
                }
            }
        };
        self.settle();
        command
    }

    fn act(
        &mut self,
        action: TuiKeybindingAction,
        keybindings: &TuiKeybindings,
    ) -> OverviewCommand {
        let page = self.page_items();
        match action {
            TuiKeybindingAction::MoveUp => self.step(Direction::Backward, 1),
            TuiKeybindingAction::MoveDown => self.step(Direction::Forward, 1),
            TuiKeybindingAction::HalfPageUp => self.step(Direction::Backward, (page / 2).max(1)),
            TuiKeybindingAction::HalfPageDown => self.step(Direction::Forward, (page / 2).max(1)),
            TuiKeybindingAction::PageUp => self.step(Direction::Backward, page),
            TuiKeybindingAction::PageDown => self.step(Direction::Forward, page),
            TuiKeybindingAction::GoToStart => self.browser_mut(self.focus).select_ratio(0, 1),
            TuiKeybindingAction::GoToEnd => self.browser_mut(self.focus).select_ratio(1, 1),
            TuiKeybindingAction::PreviousProject => {
                self.step_section_or_report(Direction::Backward);
            }
            TuiKeybindingAction::NextProject => self.step_section_or_report(Direction::Forward),
            TuiKeybindingAction::MoveLeft => self.focus = Panel::Files,
            TuiKeybindingAction::MoveRight => self.focus = Panel::Commits,
            TuiKeybindingAction::Select => return self.diff_opening(self.focus == Panel::Files),
            TuiKeybindingAction::ShowDiff => return self.diff_opening(false),
            TuiKeybindingAction::Search => self.mode = Mode::Filter(self.focus),
            TuiKeybindingAction::SortFiles => self.toggle_files_sort(),
            TuiKeybindingAction::ToggleCommitSearch => self.toggle_commit_search(),
            TuiKeybindingAction::ToggleProjectScope => return OverviewCommand::ToggleScope,
            TuiKeybindingAction::Refresh => {
                self.status.clear();
                return OverviewCommand::Refresh;
            }
            TuiKeybindingAction::Push => match self.push_request(keybindings) {
                Ok(request) => {
                    "Checking push…".clone_into(&mut self.status);
                    return OverviewCommand::Push(request);
                }
                Err(message) => self.status = message,
            },
            TuiKeybindingAction::OpenProjects => return OverviewCommand::Show(View::Projects),
            TuiKeybindingAction::OpenSettings => return OverviewCommand::Show(View::Settings),
            TuiKeybindingAction::Help => self.mode = Mode::Help { offset: 0 },
            TuiKeybindingAction::Quit => return OverviewCommand::Close,
            _ => {}
        }
        OverviewCommand::None
    }

    fn step_section_or_report(&mut self, direction: Direction) {
        match self.step_section(direction) {
            Ok(_) => self.status.clear(),
            Err(message) => message.clone_into(&mut self.status),
        }
    }

    fn browser_mut(&mut self, panel: Panel) -> &mut ListBrowser<usize> {
        match panel {
            Panel::Commits => &mut self.commits,
            Panel::Files => &mut self.files,
        }
    }

    fn step(&mut self, direction: Direction, amount: usize) {
        self.browser_mut(self.focus).select_step(direction, amount);
    }

    /// Items the focused panel last showed, for page-sized steps.
    fn page_items(&self) -> usize {
        match self.focus {
            Panel::Commits => self.commits.visible_len(),
            Panel::Files => self.files.visible_len(),
        }
        .max(1)
    }

    fn toggle_files_sort(&mut self) {
        self.files_sort = match self.files_sort {
            DiffFilesSort::Path => DiffFilesSort::Changes,
            DiffFilesSort::Changes => DiffFilesSort::Path,
        };
        self.status = match self.files_sort {
            DiffFilesSort::Path => "Files sorted by path",
            DiffFilesSort::Changes => "Files sorted by changes",
        }
        .into();
        self.files_stale = true;
    }

    fn toggle_commit_search(&mut self) {
        self.rows_stale = true;
        self.files_stale = true;
        if self.history.take().is_some() {
            self.status.clear();
            return;
        }
        let section = self.row().map_or(0, OverviewRow::section);
        let checked_out = self
            .sections
            .get(section)
            .and_then(Section::content)
            .is_some_and(|content| content.checkout.is_some());
        if !checked_out {
            self.status = "All commits search needs a checked-out local branch".into();
            return;
        }
        self.status.clear();
        self.history = Some(OverviewHistory::new(section));
        self.commits.select_first();
    }

    fn filter_key(&mut self, panel: Panel, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => return,
            KeyCode::Backspace => {
                if !self.browser_mut(panel).filter().is_empty() {
                    self.browser_mut(panel).filter_pop();
                    self.refilter(panel);
                }
            }
            _ => {
                if let Some(character) = keys::typed_character(key)
                    && self.browser_mut(panel).filter_push(character)
                {
                    self.refilter(panel);
                }
            }
        }
        self.mode = Mode::Filter(panel);
    }

    fn refilter(&mut self, panel: Panel) {
        match panel {
            Panel::Commits => {
                if let Some(history) = &mut self.history {
                    *history = OverviewHistory::new(history.section);
                }
                self.rows_stale = true;
                self.settle();
                self.commits.select_first();
            }
            Panel::Files => {
                self.refilter_files();
                self.files.select_first();
                self.file_lines.invalidate();
            }
        }
    }

    fn help_key(&mut self, key: KeyEvent, keybindings: &TuiKeybindings, offset: u16, text: &str) {
        let page = self.layout.page.body.height.saturating_sub(2).max(1);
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
            offset: offset.min(chrome::help_offset_max(text, self.layout.page.body)),
        };
    }

    fn choose_push(&mut self, start: PushStart, choice: DialogChoice) -> OverviewCommand {
        match choice {
            DialogChoice::Confirm => OverviewCommand::StartPush(self.push_started(start)),
            DialogChoice::Cancel => {
                self.status.clear();
                OverviewCommand::None
            }
        }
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
        self.mode = Mode::Push(Box::new(PushDialog::new(
            start,
            review.confirmation,
            push::CONFIRM_NAME,
        )));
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

    /// The resolved root reads report for `landing`'s repository, which a project pushed from
    /// Projects names by its catalogue path; that path until a section at it reports one.
    pub fn landing_root(&self, landing: &PushLanding) -> PathBuf {
        self.sections
            .iter()
            .filter(|section| section.source.working_directory() == Some(&landing.repository))
            .find_map(Section::repository)
            .unwrap_or(&landing.repository)
            .to_path_buf()
    }

    /// Marks the landed commit pushed in its repository's sections and reads them again, which
    /// keep listing an unpushed comparison's pushed commits.
    pub fn push_landed(&mut self, landing: &PushLanding) {
        let root = self.landing_root(landing);
        for section in &mut self.sections {
            if section.source.working_directory() == Some(&landing.repository)
                || section.repository() == Some(&root)
            {
                section.push_landed(&landing.commit);
            }
        }
        self.rows_stale = true;
        self.settle();
    }

    /// The newest pushed commit in `source`'s section.
    pub fn pushed_tip(&self, source: &SectionSource) -> Option<&CommitId> {
        self.section(source).and_then(Section::pushed_tip)
    }

    /// The comparison `source`'s section reads in place of its source after a push.
    pub fn kept_comparison(&self, source: &SectionSource) -> Option<&SectionSource> {
        self.section(source)
            .and_then(|section| section.pushed.as_ref()?.kept.as_ref())
            .map(|kept| &kept.source)
    }

    fn section(&self, source: &SectionSource) -> Option<&Section> {
        self.sections
            .iter()
            .find(|section| section.source == *source)
    }

    /// The branch search the commits panel shows while searching all commits.
    pub fn commit_search_request(&self) -> Option<SearchViewerCommits> {
        let history = self.history.as_ref()?;
        let checkout = self
            .sections
            .get(history.section)?
            .content()?
            .checkout
            .as_ref()?;
        Some(SearchViewerCommits {
            scope: ViewerCommitSearchScope::ActiveBranch(checkout.repository.clone()),
            query: self.commits.filter().to_owned(),
            time_range: CommitTimeRange::default(),
        })
    }

    pub fn commit_search_loaded(&mut self, result: ViewerCommitSearchResult) {
        let Some(history) = &mut self.history else {
            return;
        };
        history.search.replace(result);
        self.rows_stale = true;
        self.files_stale = true;
        self.settle();
        self.commits.select_first();
        self.settle();
    }

    /// Reads the highlighted history result's files once.
    pub fn history_files_request(&self) -> Option<HistoryFilesRead> {
        let history = self.history.as_ref()?;
        let row @ OverviewRow::History { .. } = self.row()? else {
            return None;
        };
        let id = rows::commit(row, &self.sections, Some(history))?.id.clone();
        let checkout = self
            .sections
            .get(history.section)?
            .content()?
            .checkout
            .as_ref()?;
        let request = history.files_request(checkout.repository.as_ref(), &id)?;
        Some(HistoryFilesRead { id, request })
    }

    pub fn history_files_loaded(
        &mut self,
        read: HistoryFilesRead,
        result: Result<TerminalOverview, String>,
    ) {
        let Some(history) = &mut self.history else {
            return;
        };
        history.files_loaded(read.id, result);
        self.rows_stale = true;
        self.files_stale = true;
        self.settle();
    }

    pub fn mouse(
        &mut self,
        mouse: MouseEvent,
        keybindings: &TuiKeybindings,
        help_text: &str,
    ) -> OverviewCommand {
        let target = self.target_at(mouse.column, mouse.row);
        self.hover =
            target.filter(|target| matches!(target, Target::Control(_) | Target::Dialog(_)));
        let clicked = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
        let command = match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::Push(dialog) => match target {
                Some(Target::Dialog(choice)) if clicked => self.choose_push(dialog.payload, choice),
                _ => {
                    self.mode = Mode::Push(dialog);
                    OverviewCommand::None
                }
            },
            Mode::Help { offset } => {
                let direction = match mouse.kind {
                    MouseEventKind::ScrollDown => Direction::Forward,
                    MouseEventKind::ScrollUp => Direction::Backward,
                    _ => {
                        self.mode = Mode::Help { offset };
                        return OverviewCommand::None;
                    }
                };
                let offset =
                    u16::try_from(direction.step(usize::from(offset), 1)).unwrap_or(u16::MAX);
                self.mode = Mode::Help {
                    offset: offset.min(chrome::help_offset_max(help_text, self.layout.page.body)),
                };
                OverviewCommand::None
            }
            mode @ (Mode::List | Mode::Filter(_)) => {
                self.mode = mode;
                self.list_mouse(mouse, target, keybindings)
            }
        };
        self.settle();
        command
    }

    fn list_mouse(
        &mut self,
        mouse: MouseEvent,
        target: Option<Target>,
        keybindings: &TuiKeybindings,
    ) -> OverviewCommand {
        match (mouse.kind, target) {
            (MouseEventKind::Down(MouseButton::Left), Some(Target::Control(control))) => {
                self.mode = Mode::List;
                return self.act(control.action, keybindings);
            }
            (MouseEventKind::Down(MouseButton::Left), Some(Target::Item(panel, item))) => {
                self.mode = Mode::List;
                let again =
                    self.focus == panel && self.browser_mut(panel).selected_item() == Some(item);
                self.focus = panel;
                if again {
                    return self.act(TuiKeybindingAction::Select, keybindings);
                }
                self.browser_mut(panel).select_item(Some(item));
            }
            (MouseEventKind::Down(MouseButton::Left), Some(Target::Filter(panel))) => {
                self.focus = panel;
                self.mode = Mode::Filter(panel);
            }
            (MouseEventKind::Down(MouseButton::Left), Some(Target::Heading(panel))) => {
                self.mode = Mode::List;
                self.focus = panel;
            }
            (
                MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left),
                Some(Target::ListScrollbar(panel)),
            ) => self.drag_scrollbar(panel, mouse.row),
            (MouseEventKind::ScrollDown | MouseEventKind::ScrollUp, _) => {
                let direction = if mouse.kind == MouseEventKind::ScrollDown {
                    Direction::Forward
                } else {
                    Direction::Backward
                };
                let position = (mouse.column, mouse.row).into();
                let panel = [
                    (Panel::Commits, self.layout.commits),
                    (Panel::Files, self.layout.files),
                ]
                .into_iter()
                .find(|(_, geometry)| {
                    geometry.is_some_and(|geometry| geometry.area().contains(position))
                })
                .map(|(panel, _)| panel);
                if let Some(panel) = panel {
                    self.focus = panel;
                    self.step(direction, WHEEL_STEP_ROWS);
                }
            }
            _ => {}
        }
        OverviewCommand::None
    }

    fn drag_scrollbar(&mut self, panel: Panel, row: u16) {
        let Some(&(area, _)) = self
            .targets
            .iter()
            .find(|(_, target)| *target == Target::ListScrollbar(panel))
        else {
            return;
        };
        self.focus = panel;
        let position = usize::from(row.saturating_sub(area.y));
        let height = usize::from(area.height.saturating_sub(1));
        self.browser_mut(panel).select_ratio(position, height);
    }

    fn target_at(&self, column: u16, row: u16) -> Option<Target> {
        self.targets
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains((column, row).into()))
            .map(|(_, target)| *target)
    }
}
