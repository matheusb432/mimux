use std::ops::Range;

use gtl_models::{
    diffs::CommitId,
    settings::{DiffFilesSort, TuiPreferences},
    tui_keybindings::TuiKeybindings,
};
use gtl_wire::{
    terminal_diff::{ROW_BYTES_MAX, pages::RowAnchor},
    viewer::push::CreateViewerPush,
};
use ratatui::layout::Rect;

use super::{
    document::{Document, FileIndex},
    help::{self, HelpScreen},
    layout::{Anchor, Layout, Scroll},
    motion::Direction,
    push::{self, PushDialog, PushId, PushReview, PushStart},
    screen::{Screen, ScreenExit, Target},
    search::{Search, SearchHit},
    selection::Selection,
    status,
    text_input::TextInput,
    theme::ThemeStyles,
};

const LAYOUT_WIDTH_MIN: usize = 22;
const PAN_STEP_COLUMNS: usize = 4;
const PAN_COLUMNS_MAX: usize = ROW_BYTES_MAX * 4;

#[derive(Clone, Copy)]
enum LayoutChange {
    Content,
    Reflow,
}

#[derive(Clone, Copy)]
enum PendingMotion {
    Scroll(Scroll),
    End,
    Ratio {
        numerator: usize,
        denominator: usize,
    },
}

#[derive(Default)]
pub(super) enum Mode {
    #[default]
    Pager,
    Search(TextInput),
    Help {
        offset: u16,
    },
    Push(Box<PushDialog>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ComparisonSource {
    Repository,
    Text,
}

#[derive(Clone, Copy)]
pub(super) enum Landmark {
    File,
    Hunk,
}

/// Which files the diff shows: every file in scope, or one of them by path, which `{` and `}`
/// replace with its neighbours in the files order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum FileScope {
    Every,
    One(String),
}

/// The file one-file mode shows, by its place in the files order.
#[derive(Clone, Copy)]
pub(super) struct ShownFile {
    pub file: FileIndex,
    pub count: usize,
}

pub(super) struct Pager {
    pub theme: ThemeStyles,
    keybindings: TuiKeybindings,
    help: String,
    pub mode: Mode,
    pub status: String,
    pub push_progress: push::PushProgress,
    /// The newest pushed commit in the comparison's repository.
    pushed: Option<CommitId>,
    source: ComparisonSource,
    files_sort: DiffFilesSort,
    file_scope: FileScope,
    /// Whether a comparison has loaded, which turns the first read's label into a refresh's.
    loaded: bool,
    pub hover: Option<Target>,
    pub selection: Option<Selection>,
    pub exit: ScreenExit,
    screen: Screen,
    targets: Vec<(Rect, Target)>,
    document: Document,
    layout: Layout,
    search: Search,
    pending_motion: Option<PendingMotion>,
    offset: usize,
    pan_columns: usize,
    wrap: bool,
    full: bool,
    content_width: u16,
    page_rows: usize,
}

impl Pager {
    pub fn new(theme: ThemeStyles, source: ComparisonSource, keybindings: TuiKeybindings) -> Self {
        Self {
            theme,
            help: help::text(&keybindings, HelpScreen::Diff),
            keybindings,
            mode: Mode::Pager,
            status: String::new(),
            push_progress: push::PushProgress::default(),
            pushed: None,
            source,
            files_sort: DiffFilesSort::default(),
            file_scope: FileScope::Every,
            loaded: false,
            hover: None,
            selection: None,
            exit: ScreenExit::Quit,
            screen: Screen::default(),
            targets: Vec::new(),
            document: Document::default(),
            layout: Layout::default(),
            search: Search::default(),
            pending_motion: None,
            offset: 0,
            pan_columns: 0,
            wrap: true,
            full: false,
            content_width: 0,
            page_rows: 1,
        }
    }

    #[must_use]
    pub const fn with_preferences(mut self, preferences: TuiPreferences) -> Self {
        self.wrap = preferences.wrap_lines;
        self.full = preferences.full_context;
        self.files_sort = preferences.files_sort;
        self
    }

    /// Marks `tip` and the commits before it pushed.
    #[must_use]
    pub fn with_pushed(mut self, tip: Option<CommitId>) -> Self {
        self.pushed = tip;
        self
    }

    /// Shows only `path` once the comparison loads.
    #[must_use]
    pub fn with_file(mut self, path: String) -> Self {
        self.file_scope = FileScope::One(path);
        self
    }

    pub const fn preferences(&self) -> TuiPreferences {
        TuiPreferences {
            wrap_lines: self.wrap,
            full_context: self.full,
            files_sort: self.files_sort,
        }
    }

    pub const fn screen(&self) -> &Screen {
        &self.screen
    }

    pub const fn keybindings(&self) -> &TuiKeybindings {
        &self.keybindings
    }

    pub fn help(&self) -> &str {
        &self.help
    }

    #[cfg(test)]
    pub fn targets(&self) -> &[(Rect, Target)] {
        &self.targets
    }

    pub fn target_at(&self, column: u16, row: u16) -> Option<Target> {
        self.targets
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains((column, row).into()))
            .map(|(_, target)| *target)
    }

    pub const fn document(&self) -> &Document {
        &self.document
    }

    pub const fn layout(&self) -> &Layout {
        &self.layout
    }

    pub const fn search(&self) -> &Search {
        &self.search
    }

    pub const fn offset(&self) -> usize {
        self.offset
    }

    pub const fn pan_columns(&self) -> usize {
        self.pan_columns
    }

    pub const fn wrap(&self) -> bool {
        self.wrap
    }

    pub const fn full(&self) -> bool {
        self.full
    }

    pub const fn page_rows(&self) -> usize {
        self.page_rows
    }

    /// Whether a comparison has replaced the loading placeholder.
    pub const fn has_loaded(&self) -> bool {
        self.loaded
    }

    pub const fn loading_label(&self) -> &'static str {
        if self.loaded {
            "Refreshing comparison…"
        } else {
            "Reading comparison…"
        }
    }

    pub fn current_file(&self) -> Option<FileIndex> {
        self.layout.entry_at(self.offset).map(|entry| entry.file)
    }

    /// Whether the diff shows one file rather than every file.
    pub const fn shows_one_file(&self) -> bool {
        matches!(self.file_scope, FileScope::One(_))
    }

    /// The one file shown, once the comparison that lists it has loaded.
    pub fn shown_file(&self) -> Option<ShownFile> {
        let FileScope::One(path) = &self.file_scope else {
            return None;
        };
        self.document.file_index(path).map(|file| ShownFile {
            file,
            count: self.document.file_count(),
        })
    }

    /// The files the layout covers, in the files order.
    fn laid_out_files(&self) -> Range<usize> {
        self.shown_file()
            .map_or(0..self.document.file_count(), |shown| {
                shown.file.get()..shown.file.get() + 1
            })
    }

    pub fn diff_scrollbar(&self) -> Option<Rect> {
        (self.layout.screen_rows() > self.page_rows).then(|| {
            Rect::new(
                self.screen.page.body.right().saturating_sub(1),
                self.screen.content.y,
                1,
                self.screen.content.height,
            )
        })
    }

    pub fn prepare_frame(&mut self, width: u16, height: u16) {
        self.resize(width, height);
        self.prepare_view();
        self.targets.clear();
        if self.screen.is_too_small() {
            return;
        }
        if let Some(scrollbar) = self
            .diff_scrollbar()
            .filter(|_| !matches!(self.mode, Mode::Help { .. }))
        {
            self.targets.push((scrollbar, Target::Scrollbar));
        }
        self.screen.page.push_control_targets(&mut self.targets);
        if let Mode::Push(dialog) = &mut self.mode {
            dialog.place(self.screen.page.area, &self.keybindings);
            self.targets.clear();
            dialog.push_targets(&mut self.targets);
        }
    }

    fn resize(&mut self, width: u16, height: u16) {
        let area = Rect::new(0, 0, width, height);
        let status_height = match self.mode {
            Mode::Search(_) => 1,
            _ if self.push_progress.is_running() => push::PushProgress::height(height),
            _ => status::height(&self.status, width, height),
        };
        if self.screen.page.area == area
            && self.screen.page.status.height == status_height
            && self.screen.exit == self.exit
        {
            return;
        }
        self.screen = Screen::new(area, &self.keybindings, status_height, self.exit);
        self.page_rows = usize::from(self.screen.content.height).max(1);
        if self.screen.content.width != self.content_width {
            self.content_width = self.screen.content.width;
            self.relayout(LayoutChange::Reflow);
        }
        self.clamp();
    }

    pub fn restyle(&mut self, theme: ThemeStyles, keybindings: TuiKeybindings) {
        self.theme = theme;
        if keybindings != self.keybindings {
            self.help = help::text(&keybindings, HelpScreen::Diff);
            self.keybindings = keybindings;
            self.screen = Screen::default();
        }
    }

    /// Drops the comparison, its page session, and the view of it once the diff closes, keeping
    /// the preferences and push progress the next diff carries over.
    pub fn release(&mut self) {
        if !self.loaded && self.document.pages.is_none() {
            return;
        }
        self.loaded = false;
        self.document = Document::default();
        self.layout = Layout::default();
        self.search = Search::default();
        self.selection = None;
        self.pending_motion = None;
        self.offset = 0;
    }

    /// Shows preferences saved elsewhere, such as in Settings or the Overview's files sort.
    pub fn set_preferences(&mut self, preferences: TuiPreferences) {
        if self.files_sort != preferences.files_sort {
            self.files_sort = preferences.files_sort;
            let anchor = self.layout.anchor(&self.document, self.offset);
            self.document.sort_files(self.files_sort);
            self.relayout_at(anchor, LayoutChange::Content);
        }
        if self.wrap != preferences.wrap_lines {
            self.toggle_wrap();
        }
        if self.full != preferences.full_context {
            self.toggle_full_context();
        }
    }

    pub fn replace(&mut self, mut document: Document) {
        document.sort_files(self.files_sort);
        let anchor = (document.changes() == self.document.changes())
            .then(|| self.layout.anchor(&self.document, self.offset))
            .flatten();
        self.loaded = true;
        self.document = document;
        let mut notes = self.document.notes().to_vec();
        if let FileScope::One(path) = &self.file_scope
            && self.document.file_index(path).is_none()
        {
            notes.push(format!("{path} has no changes here; showing every file"));
            self.file_scope = FileScope::Every;
        }
        self.relayout_at(anchor, LayoutChange::Content);
        if let Some((source, row)) = self.document.initial_position.take()
            && let Some(file) = self.document.display_file(source)
            && let Some(start) = self.layout.file_entry(file)
        {
            self.move_to(self.layout.screen_start(start + 1 + row));
        }
        self.status = notes.join(" · ");
    }

    fn relayout(&mut self, change: LayoutChange) {
        let anchor = self.layout.anchor(&self.document, self.offset);
        self.relayout_at(anchor, change);
    }

    fn relayout_at(&mut self, anchor: Option<Anchor>, change: LayoutChange) {
        self.pending_motion = None;
        let layout = Layout::new(
            &self.document,
            self.laid_out_files(),
            usize::from(self.content_width).max(LAYOUT_WIDTH_MIN),
            self.wrap,
            self.full,
            self.theme.row_markers,
        );
        match change {
            LayoutChange::Content => {
                self.selection = None;
                self.search.rebuild(&self.document, &layout);
            }
            LayoutChange::Reflow => self.search.reset_cursor(),
        }
        self.layout = layout;
        self.offset = anchor
            .and_then(|anchor| self.layout.locate(&self.document, &anchor))
            .unwrap_or(0);
        self.clamp();
        self.prepare_view();
    }

    fn prepare_view(&mut self) {
        if self.pending_motion.is_none() {
            self.layout.waiting = None;
        }
        let waiting = self.layout.waiting;
        self.layout
            .prepare_view(&self.document, self.offset, self.page_rows);
        if self.pending_motion.is_some() && waiting.is_some() {
            self.layout.waiting = waiting;
        }
    }

    fn clamp(&mut self) {
        self.offset = self.offset.min(self.layout.screen_rows().saturating_sub(1));
    }

    fn move_to(&mut self, offset: usize) {
        self.pending_motion = None;
        self.search.reset_cursor();
        self.offset = offset;
        self.clamp();
        self.prepare_view();
    }

    pub fn scroll(&mut self, direction: Direction, rows: usize) {
        let entry = self.layout.entry_index_at(self.offset).unwrap_or(0);
        let part = self.offset - self.layout.screen_start(entry);
        let motion = match self.pending_motion {
            Some(PendingMotion::Scroll(mut cursor)) if cursor.direction == direction => {
                cursor.rows = cursor.rows.saturating_add(rows);
                PendingMotion::Scroll(cursor)
            }
            _ => PendingMotion::Scroll(Scroll {
                entry,
                part: Some(part),
                direction,
                rows,
            }),
        };
        self.perform_motion(motion);
    }

    pub fn scroll_to_start(&mut self) {
        self.move_to(0);
    }

    pub fn scroll_to_end(&mut self) {
        self.perform_motion(PendingMotion::End);
    }

    pub fn scroll_to_ratio(&mut self, numerator: usize, denominator: usize) {
        if numerator >= denominator {
            self.scroll_to_end();
        } else {
            self.perform_motion(PendingMotion::Ratio {
                numerator,
                denominator,
            });
        }
    }

    fn perform_motion(&mut self, motion: PendingMotion) {
        self.layout.waiting = None;
        self.offset = match motion {
            PendingMotion::Scroll(cursor) => self.layout.scroll_from(&self.document, cursor),
            PendingMotion::End => self.layout.end_offset(&self.document, self.page_rows),
            PendingMotion::Ratio {
                numerator,
                denominator,
            } => self
                .layout
                .ratio_offset(&self.document, numerator, denominator),
        };
        self.pending_motion = self.layout.waiting.map(|_| match motion {
            PendingMotion::Scroll(_) => self
                .layout
                .pending_scroll
                .map_or(motion, PendingMotion::Scroll),
            _ => motion,
        });
        self.search.reset_cursor();
        self.clamp();
        self.prepare_view();
    }

    pub fn row_request(&self) -> Option<super::paging::RowRequest> {
        let pages = self.document.pages.as_ref().filter(|pages| !pages.failed)?;
        let entry = self.layout.entry(self.layout.waiting?);
        let row = entry.row_index?;
        let file = self.document.source_file(entry.file);
        if pages.row(file, row).is_some() {
            return None;
        }
        let mut start = row.saturating_sub(32);
        if pages.row(file, start).is_some() {
            start = row;
        }
        let count =
            (pages.layouts[file].rows() - start).min(gtl_wire::terminal_diff::BATCH_ROWS_MAX);
        let window = gtl_wire::terminal_diff::pages::RowWindow::try_new(file, start, count).ok()?;
        Some(super::paging::RowRequest {
            session: pages.session.clone(),
            window,
        })
    }

    pub fn rows_read(&mut self, read: super::paging::RowRead) {
        let Some(pages) = self
            .document
            .pages
            .as_mut()
            .filter(|pages| pages.session.same(&read.request.session))
        else {
            return;
        };
        match read.result {
            Ok(rows) => pages.insert(read.request.window, rows),
            Err(error) => {
                pages.failed = true;
                self.status = format!("Could not load rows: {error}");
                return;
            }
        }
        self.layout.prune(&self.document);
        if let Some(motion) = self.pending_motion {
            self.perform_motion(motion);
        } else {
            self.prepare_view();
        }
    }

    pub fn search_request(&self) -> Option<super::paging::SearchRequest> {
        let pages = self.document.pages.as_ref().filter(|pages| !pages.failed)?;
        (self.search.pending && !self.search.query().is_empty()).then(|| {
            super::paging::SearchRequest {
                session: pages.session.clone(),
                query: self.search.query().to_owned(),
            }
        })
    }

    pub fn search_read(&mut self, read: super::paging::SearchRead) {
        let Some(pages) = self
            .document
            .pages
            .as_mut()
            .filter(|pages| pages.session.same(&read.request.session))
        else {
            return;
        };
        if self.search.query() != read.request.query {
            return;
        }
        let found = match read.result {
            Ok(found) => found,
            Err(error) => {
                pages.failed = true;
                self.search.pending = false;
                self.status = format!("Could not search: {error}");
                return;
            }
        };
        let needle = self.search.query().to_lowercase();
        let mut matches = Vec::new();
        for (file, _) in self.document.files() {
            let Some(start) = self.layout.file_entry(file) else {
                continue;
            };
            let rows = &found[self.document.source_file(file)];
            if self
                .layout
                .text(&self.document, &self.layout.entry(start))
                .to_lowercase()
                .contains(&needle)
            {
                matches.push(start);
            }
            matches.extend(rows.iter().map(|row| start + 1 + row));
        }
        self.search.complete(matches);
        if self.search.jump_pending {
            self.search.jump_pending = false;
            self.find_first();
        }
    }

    pub fn needs_context(&self) -> bool {
        self.document
            .pages
            .as_ref()
            .is_some_and(|pages| !pages.failed && pages.full != self.full)
    }

    /// Where a read opens: the shown row, or else the start of the one file to show, so the
    /// first page carries it.
    pub fn row_anchor(&self) -> Option<RowAnchor> {
        self.layout
            .remote_anchor(&self.document, self.offset)
            .or_else(|| match &self.file_scope {
                FileScope::One(path) if !self.loaded => Some(RowAnchor {
                    path: path.clone(),
                    old_line_number: None,
                    new_line_number: None,
                }),
                FileScope::One(_) | FileScope::Every => None,
            })
    }

    pub fn jump(&mut self, landmark: Landmark, direction: Direction) {
        self.search.reset_cursor();
        let starts = match landmark {
            Landmark::File => self.layout.file_starts(),
            Landmark::Hunk => self.layout.hunk_starts(),
        };
        let destination = match direction {
            Direction::Forward => starts.get(
                starts.partition_point(|&entry| self.layout.screen_start(entry) <= self.offset),
            ),
            Direction::Backward => starts
                .partition_point(|&entry| self.layout.screen_start(entry) < self.offset)
                .checked_sub(1)
                .and_then(|index| starts.get(index)),
        };
        if let Some(&start) = destination {
            self.move_to(self.layout.screen_start(start));
        }
    }

    /// Moves to the neighbouring file: within the continuous diff, or by showing that file alone.
    pub fn step_file(&mut self, direction: Direction) {
        let Some(shown) = self.shown_file() else {
            self.jump(Landmark::File, direction);
            return;
        };
        let neighbour = match direction {
            Direction::Forward => Some(shown.file.get() + 1).filter(|&next| next < shown.count),
            Direction::Backward => shown.file.get().checked_sub(1),
        };
        let Some(neighbour) = neighbour else {
            self.status = match direction {
                Direction::Forward => "This is the last file",
                Direction::Backward => "This is the first file",
            }
            .into();
            return;
        };
        let path = self
            .document
            .files()
            .nth(neighbour)
            .map(|(_, file)| file.path.clone());
        if let Some(path) = path {
            self.file_scope = FileScope::One(path);
            self.status.clear();
            self.relayout_at(None, LayoutChange::Content);
        }
    }

    pub fn pan(&mut self, direction: Direction) {
        self.pan_columns = direction
            .step(self.pan_columns, PAN_STEP_COLUMNS)
            .min(PAN_COLUMNS_MAX);
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.pan_columns = 0;
        self.relayout(LayoutChange::Reflow);
    }

    pub fn toggle_full_context(&mut self) {
        self.full = !self.full;
        self.relayout(LayoutChange::Content);
    }

    pub fn set_search(&mut self, query: String) {
        self.search = Search::new(query, &self.document, &self.layout);
    }

    pub fn find_first(&mut self) {
        if self.search.pending {
            self.search.jump_pending = true;
            self.status = "Searching…".into();
            return;
        }
        if !self.search.query().is_empty() {
            let entry = self.layout.entry_index_at(self.offset).unwrap_or(0);
            let entry = entry + usize::from(self.offset > self.layout.screen_start(entry));
            let hit = self.search.first_from(entry);
            self.show_search_hit(hit);
        }
    }

    pub fn find_next(&mut self, direction: Direction) {
        if self.search.pending {
            self.status = "Searching…".into();
            return;
        }
        if !self.search.query().is_empty() {
            let entry = self.layout.entry_index_at(self.offset).unwrap_or(0);
            let entry = entry
                + usize::from(
                    matches!(direction, Direction::Backward)
                        && self.offset > self.layout.screen_start(entry),
                );
            let hit = self.search.next(entry, direction);
            self.show_search_hit(hit);
        }
    }

    fn show_search_hit(&mut self, hit: Option<SearchHit>) {
        self.status = match hit {
            Some(hit) => {
                self.offset = self.layout.screen_start(hit.entry);
                self.clamp();
                self.prepare_view();
                format!(
                    "Match {}/{}: {}",
                    hit.number,
                    self.search.match_count(),
                    self.search.query()
                )
            }
            None => format!("No matches: {}", self.search.query()),
        };
    }

    pub fn load_failed(&mut self, message: String) {
        if let Some(pages) = &self.document.pages
            && pages.full != self.full
        {
            self.full = pages.full;
            self.relayout(LayoutChange::Content);
        }
        self.status = message;
    }

    pub fn begin_push(&mut self) -> Option<CreateViewerPush> {
        let checkout = match (self.source, self.document.checkout()) {
            (ComparisonSource::Text, _) => {
                self.status = "Text and remote diffs cannot push".into();
                return None;
            }
            (ComparisonSource::Repository, _) if self.document.shows_uncommitted() => {
                self.status =
                    "Uncommitted changes cannot push; push a commit from the overview".into();
                return None;
            }
            (ComparisonSource::Repository, None) => {
                self.status = format!(
                    "No branch is checked out; {}",
                    help::refresh_hint(&self.keybindings)
                );
                return None;
            }
            (ComparisonSource::Repository, Some(checkout)) => checkout.clone(),
        };
        let Some(commit) = self.document.push_commit() else {
            self.status = "This comparison shows no commits to push".into();
            return None;
        };
        let request = CreateViewerPush::Terminal {
            checkout,
            commit: self.document.commit(commit).id.clone(),
        };
        self.status = "Checking push…".into();
        Some(request)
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

    pub fn confirm_push(&mut self, start: PushStart) -> PushStart {
        self.mode = Mode::Pager;
        self.push_started(start)
    }

    pub fn cancel_push(&mut self) {
        self.mode = Mode::Pager;
        self.status.clear();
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

    /// Marks `commit` pushed unless a newer listed commit already is.
    pub fn push_landed(&mut self, commit: &CommitId) {
        let position = |id: &CommitId| self.document.commit_ids().position(|listed| listed == id);
        let newer_pushed = self
            .pushed
            .as_ref()
            .and_then(position)
            .zip(position(commit))
            .is_some_and(|(pushed, landed)| pushed < landed);
        if !newer_pushed {
            self.pushed = Some(commit.clone());
        }
    }

    /// Marks a diff whose shown commits are all pushed, or counts the pushed ones among the
    /// comparison's.
    pub fn pushed_label(&self) -> Option<String> {
        if self.document.shows_uncommitted() {
            return None;
        }
        let from = push::pushed_from(self.document.commit_ids(), self.pushed.as_ref())?;
        let shown_from = self
            .document
            .selected_commit()
            .map_or(0, super::document::CommitIndex::get);
        if shown_from >= from {
            return Some(push::PUSHED_MARK.to_owned());
        }
        let total = self.document.commit_ids().len();
        self.document
            .selected_commit()
            .is_none()
            .then(|| format!(" ✓ {} of {total} pushed", total - from))
    }
}
