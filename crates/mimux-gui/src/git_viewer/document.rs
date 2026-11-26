//! The diff a git window tab shows, as one scrolled list of rows: each displayed file's header,
//! then its rows when it is expanded. The git module streams a file's rows in windows of
//! [`ROWS_PER_WINDOW`] rows; the document records which windows it holds, which are loading, and
//! which failed, and names the windows a visible range still needs.

use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use gtl_wire::viewer::{
    ViewerDiffFileId, ViewerFileSummary, ViewerRowContentId, ViewerRowRange, ViewerSplitRow,
    ViewerUnifiedRow, ViewerViewIdentity,
};

use super::copy_text::SelectedRows;

pub const ROWS_PER_WINDOW: u32 = 64;
/// Bounds the rows the document keeps; the windows that arrived first go first.
const WINDOWS_MAX: usize = 4096;
/// Bounds the windows one visible range asks for at once.
const DEMANDS_MAX: usize = 32;
const RETRY_ATTEMPTS_MAX: u32 = 6;
const RETRY_DELAY_FIRST: Duration = Duration::from_millis(150);
const RETRY_DELAY_MAX: Duration = Duration::from_secs(4);

/// A window of a file's rows, as the git module streamed them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowRows {
    Unified(Vec<ViewerUnifiedRow>),
    Split(Vec<ViewerSplitRow>),
}

impl WindowRows {
    fn len(&self) -> usize {
        match self {
            Self::Unified(rows) => rows.len(),
            Self::Split(rows) => rows.len(),
        }
    }
}

#[derive(Clone, Debug)]
enum WindowState {
    Loading,
    Loaded {
        rows: WindowRows,
        line_number_digits: u32,
    },
    Failed {
        message: String,
        attempts: u32,
        retry_at: Option<Instant>,
    },
}

/// One file's windows, by their index within the file, so a row finds its window without
/// building a key, and the widest line number among those loaded, which every drawn row needs.
#[derive(Default)]
struct FileWindows {
    states: HashMap<u32, WindowState>,
    line_number_digits: Option<u32>,
}

impl FileWindows {
    /// Records `state` for `window`, returning whether the window was loaded before.
    fn insert(&mut self, window: u32, state: WindowState) -> bool {
        if let WindowState::Loaded {
            line_number_digits, ..
        } = &state
        {
            self.line_number_digits = self.line_number_digits.max(Some(*line_number_digits));
        }
        let previous = self.states.insert(window, state);
        let was_loaded = matches!(previous, Some(WindowState::Loaded { .. }));
        if was_loaded {
            self.measure_line_numbers();
        }
        was_loaded
    }

    fn evict(&mut self, window: u32) {
        if self.states.remove(&window).is_some() {
            self.measure_line_numbers();
        }
    }

    fn retain(&mut self, keep: impl FnMut(&u32, &mut WindowState) -> bool) {
        self.states.retain(keep);
        self.measure_line_numbers();
    }

    fn measure_line_numbers(&mut self) {
        self.line_number_digits = self
            .states
            .values()
            .filter_map(|state| match state {
                WindowState::Loaded {
                    line_number_digits, ..
                } => Some(*line_number_digits),
                _ => None,
            })
            .max();
    }
}

/// A row of the document, as the canvas draws it.
#[derive(Clone, Copy, Debug)]
pub enum DocumentRow<'document> {
    FileHeader {
        file: usize,
        summary: &'document ViewerFileSummary,
        expanded: bool,
    },
    Unified {
        file: usize,
        row: &'document ViewerUnifiedRow,
    },
    Split {
        file: usize,
        row: &'document ViewerSplitRow,
    },
    /// A row whose window is not loaded: loading, or failed with this message.
    Placeholder {
        file: usize,
        failure: Option<&'document str>,
    },
}

impl DocumentRow<'_> {
    #[must_use]
    pub const fn file(&self) -> usize {
        match self {
            Self::FileHeader { file, .. }
            | Self::Unified { file, .. }
            | Self::Split { file, .. }
            | Self::Placeholder { file, .. } => *file,
        }
    }
}

/// A window of rows the document needs from the git module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDemand {
    pub identity: ViewerViewIdentity,
    pub file: ViewerDiffFileId,
    pub range: ViewerRowRange,
}

#[derive(Default)]
pub struct DiffDocument {
    identity: Option<ViewerViewIdentity>,
    content_id: Option<ViewerRowContentId>,
    files: Vec<ViewerFileSummary>,
    /// Whether each displayed file shows its rows, by path, kept while the tab stays.
    expanded_by_path: HashMap<String, bool>,
    /// The document row each file's header takes; one more entry holds the document's length.
    header_rows: Vec<u64>,
    /// Each file's windows, by the file's id.
    windows: HashMap<String, FileWindows>,
    /// Loaded windows in the order they arrived, once each, which eviction follows.
    loaded_order: VecDeque<(String, u32)>,
}

impl DiffDocument {
    /// Shows `files` of the view with `identity` and `content_id`. Rows already held stay when
    /// the view's identity and content are unchanged; a new tab forgets which files were folded.
    pub fn set_view(
        &mut self,
        identity: ViewerViewIdentity,
        content_id: ViewerRowContentId,
        files: Vec<ViewerFileSummary>,
    ) {
        let same_rows =
            self.identity.as_ref() == Some(&identity) && self.content_id == Some(content_id);
        if !same_rows {
            self.windows.clear();
            self.loaded_order.clear();
        }
        if self.identity.as_ref().map(|current| current.tab_id) != Some(identity.tab_id) {
            self.expanded_by_path.clear();
        }
        for file in &files {
            self.expanded_by_path
                .entry(path_key(file))
                .or_insert(file.initially_expanded);
        }
        self.identity = Some(identity);
        self.content_id = Some(content_id);
        self.files = files;
        self.lay_out();
    }

    /// Forgets the view, as when no tab is ready.
    pub fn clear(&mut self) {
        *self = Self {
            expanded_by_path: std::mem::take(&mut self.expanded_by_path),
            ..Self::default()
        };
    }

    #[must_use]
    pub const fn identity(&self) -> Option<&ViewerViewIdentity> {
        self.identity.as_ref()
    }

    #[must_use]
    pub fn files(&self) -> &[ViewerFileSummary] {
        &self.files
    }

    fn lay_out(&mut self) {
        self.header_rows.clear();
        let mut row = 0;
        for file in &self.files {
            self.header_rows.push(row);
            row += 1;
            if self.is_expanded(file) {
                row += file.row_count as u64;
            }
        }
        self.header_rows.push(row);
    }

    fn is_expanded(&self, file: &ViewerFileSummary) -> bool {
        self.expanded_by_path
            .get(&path_key(file))
            .copied()
            .unwrap_or(file.initially_expanded)
    }

    #[must_use]
    pub fn file_expanded(&self, file: usize) -> bool {
        self.files
            .get(file)
            .is_some_and(|summary| self.is_expanded(summary))
    }

    #[must_use]
    pub fn row_count(&self) -> u64 {
        self.header_rows.last().copied().unwrap_or(0)
    }

    /// The document row of `file`'s header.
    #[must_use]
    pub fn header_row(&self, file: usize) -> Option<u64> {
        (file < self.files.len()).then(|| self.header_rows[file])
    }

    /// The file a document row belongs to, and the row's index within the file, `None` for its
    /// header.
    #[must_use]
    pub fn locate(&self, row: u64) -> Option<(usize, Option<u32>)> {
        if row >= self.row_count() {
            return None;
        }
        let file = self.header_rows.partition_point(|&start| start <= row) - 1;
        let offset = row - self.header_rows[file];
        Some((
            file,
            offset
                .checked_sub(1)
                .map(|index| u32::try_from(index).unwrap_or(u32::MAX)),
        ))
    }

    #[must_use]
    pub fn row(&self, row: u64) -> Option<DocumentRow<'_>> {
        let (file, index) = self.locate(row)?;
        let summary = &self.files[file];
        let Some(index) = index else {
            return Some(DocumentRow::FileHeader {
                file,
                summary,
                expanded: self.is_expanded(summary),
            });
        };
        let window = index / ROWS_PER_WINDOW;
        let offset = (index % ROWS_PER_WINDOW) as usize;
        Some(match self.window_state(summary.id.as_str(), window) {
            Some(WindowState::Loaded { rows, .. }) => match rows {
                WindowRows::Unified(rows) => rows.get(offset).map_or(
                    DocumentRow::Placeholder {
                        file,
                        failure: None,
                    },
                    |row| DocumentRow::Unified { file, row },
                ),
                WindowRows::Split(rows) => rows.get(offset).map_or(
                    DocumentRow::Placeholder {
                        file,
                        failure: None,
                    },
                    |row| DocumentRow::Split { file, row },
                ),
            },
            Some(WindowState::Failed { message, .. }) => DocumentRow::Placeholder {
                file,
                failure: Some(message),
            },
            Some(WindowState::Loading) | None => DocumentRow::Placeholder {
                file,
                failure: None,
            },
        })
    }

    /// The source rows among document rows `first..=last`, by file, leaving out file headers and
    /// folded files.
    #[must_use]
    pub fn selected_rows(&self, first: u64, last: u64) -> Vec<SelectedRows> {
        let last = last.saturating_add(1);
        self.files
            .iter()
            .zip(self.header_rows.windows(2))
            .filter_map(|(summary, bounds)| {
                let rows_start = bounds[0] + 1;
                let start = first.clamp(rows_start, bounds[1]) - rows_start;
                let end = last.clamp(rows_start, bounds[1]) - rows_start;
                (start < end).then(|| SelectedRows {
                    file: summary.id.clone(),
                    path: path_key(summary),
                    rows: u32::try_from(start).unwrap_or(u32::MAX)
                        ..u32::try_from(end).unwrap_or(u32::MAX),
                })
            })
            .collect()
    }

    /// The widest line number among `file`'s loaded windows, in digits.
    #[must_use]
    pub fn line_number_digits(&self, file: usize) -> u32 {
        let Some(summary) = self.files.get(file) else {
            return 1;
        };
        self.windows
            .get(summary.id.as_str())
            .and_then(|windows| windows.line_number_digits)
            .unwrap_or(1)
    }

    fn window_state(&self, file: &str, window: u32) -> Option<&WindowState> {
        self.windows.get(file)?.states.get(&window)
    }

    /// Shows or hides `file`'s rows.
    pub fn set_expanded(&mut self, file: usize, expanded: bool) {
        if let Some(summary) = self.files.get(file) {
            self.expanded_by_path.insert(path_key(summary), expanded);
            self.lay_out();
        }
    }

    pub fn set_all_expanded(&mut self, expanded: bool) {
        for summary in &self.files {
            self.expanded_by_path.insert(path_key(summary), expanded);
        }
        self.lay_out();
    }

    /// The windows rows `first..=last` need that are neither held, loading, nor waiting to retry,
    /// marked loading. At most [`DEMANDS_MAX`] at a time.
    pub fn take_demands(&mut self, first: u64, last: u64, now: Instant) -> Vec<WindowDemand> {
        let Some(identity) = self.identity else {
            return Vec::new();
        };
        let mut wanted = Vec::new();
        let last = last.min(self.row_count().saturating_sub(1));
        let mut row = first;
        while row <= last && wanted.len() < DEMANDS_MAX {
            let Some((file, index)) = self.locate(row) else {
                break;
            };
            let Some(index) = index else {
                row += 1;
                continue;
            };
            let window = index / ROWS_PER_WINDOW;
            if self.window_due(self.files[file].id.as_str(), window, now)
                && let Some(range) = self.window_range(file, window)
            {
                wanted.push((window, self.files[file].id.clone(), range));
            }
            // Skip to the next window of this file, so no window is visited twice.
            row = self.header_rows[file] + 1 + u64::from(window + 1) * u64::from(ROWS_PER_WINDOW);
            if file + 1 < self.files.len() {
                row = row.min(self.header_rows[file + 1]);
            }
        }
        wanted
            .into_iter()
            .map(|(window, file, range)| {
                self.windows
                    .entry(file.as_str().to_owned())
                    .or_default()
                    .insert(window, WindowState::Loading);
                WindowDemand {
                    identity,
                    file,
                    range,
                }
            })
            .collect()
    }

    /// The rows of `file` the window at `window` holds.
    fn window_range(&self, file: usize, window: u32) -> Option<ViewerRowRange> {
        let rows = u32::try_from(self.files.get(file)?.row_count).unwrap_or(u32::MAX);
        let start = window * ROWS_PER_WINDOW;
        ViewerRowRange::try_new(start, ROWS_PER_WINDOW.min(rows.checked_sub(start)?)).ok()
    }

    /// Whether a window is neither held nor loading, or failed and may be asked for again.
    fn window_due(&self, file: &str, window: u32, now: Instant) -> bool {
        match self.window_state(file, window) {
            None => true,
            Some(WindowState::Failed {
                retry_at: Some(at), ..
            }) => *at <= now,
            Some(_) => false,
        }
    }

    /// Records the rows a demand brought. Rows of another view are dropped.
    pub fn apply_rows(&mut self, demand: &WindowDemand, rows: WindowRows, line_number_digits: u32) {
        if self.identity.as_ref() != Some(&demand.identity)
            || u32::try_from(rows.len()).ok() != Some(demand.range.count())
        {
            return;
        }
        let file = demand.file.as_str();
        let window = demand.range.start() / ROWS_PER_WINDOW;
        let was_loaded = self.windows.entry(file.to_owned()).or_default().insert(
            window,
            WindowState::Loaded {
                rows,
                line_number_digits,
            },
        );
        if !was_loaded {
            self.loaded_order.push_back((file.to_owned(), window));
        }
        while self.loaded_order.len() > WINDOWS_MAX {
            let Some((file, window)) = self.loaded_order.pop_front() else {
                break;
            };
            if let Some(windows) = self.windows.get_mut(&file) {
                windows.evict(window);
            }
        }
    }

    /// Records that a demand failed; a retryable failure is asked for again after a delay that
    /// doubles with each attempt, up to [`RETRY_ATTEMPTS_MAX`] attempts.
    pub fn fail_rows(
        &mut self,
        demand: &WindowDemand,
        message: String,
        retryable: bool,
        now: Instant,
    ) {
        if self.identity.as_ref() != Some(&demand.identity) {
            return;
        }
        let window = demand.range.start() / ROWS_PER_WINDOW;
        let windows = self
            .windows
            .entry(demand.file.as_str().to_owned())
            .or_default();
        let attempts = match windows.states.get(&window) {
            Some(WindowState::Failed { attempts, .. }) => attempts + 1,
            _ => 1,
        };
        let retry_at = (retryable && attempts < RETRY_ATTEMPTS_MAX).then(|| {
            now + RETRY_DELAY_FIRST
                .saturating_mul(1 << (attempts - 1))
                .min(RETRY_DELAY_MAX)
        });
        windows.insert(
            window,
            WindowState::Failed {
                message,
                attempts,
                retry_at,
            },
        );
    }

    /// Whether a demanded window has not answered yet.
    #[must_use]
    pub fn has_loading(&self) -> bool {
        self.window_states()
            .any(|state| matches!(state, WindowState::Loading))
    }

    /// When the next failed window may be asked for again.
    #[must_use]
    pub fn next_retry(&self) -> Option<Instant> {
        self.window_states()
            .filter_map(|state| match state {
                WindowState::Failed { retry_at, .. } => *retry_at,
                _ => None,
            })
            .min()
    }

    /// Forgets demands still loading, as when the connection drops, so they are asked for again.
    pub fn cancel_loading(&mut self) {
        for windows in self.windows.values_mut() {
            windows.retain(|_, state| !matches!(state, WindowState::Loading));
        }
    }

    fn window_states(&self) -> impl Iterator<Item = &WindowState> {
        self.windows
            .values()
            .flat_map(|windows| windows.states.values())
    }
}

fn path_key(file: &ViewerFileSummary) -> String {
    file.path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        diffs::DiffLineCount,
        paths::RepositoryRelativePath,
        viewer::{ViewerRangeGeneration, ViewerSelectionGeneration, ViewerTabId},
    };
    use gtl_wire::viewer::{
        ViewerCodeLine, ViewerFileStatus, ViewerRenderOptions, ViewerUnifiedSourceRow,
    };

    use super::*;

    fn identity(tab: u64) -> ViewerViewIdentity {
        ViewerViewIdentity {
            tab_id: ViewerTabId::try_new(tab).unwrap(),
            range_generation: ViewerRangeGeneration::new(0),
            selection_generation: ViewerSelectionGeneration::new(0),
            render_options: ViewerRenderOptions {
                wrap_lines: false,
                layout: gtl_wire::viewer::ViewerDiffLayout::Unified,
                density: gtl_wire::viewer::ViewerDiffDensity::Compact,
            },
        }
    }

    fn file(index: usize, path: &str, rows: usize, expanded: bool) -> ViewerFileSummary {
        ViewerFileSummary {
            review: None,
            review_comments: Vec::new(),
            source_id: None,
            id: ViewerDiffFileId::for_index(index),
            path: RepositoryRelativePath::try_new(std::path::PathBuf::from(path)).unwrap(),
            absolute_path: None,
            anchor_id: format!("file-{index}"),
            added: DiffLineCount::new(1),
            removed: DiffLineCount::new(0),
            status: ViewerFileStatus::Modified,
            can_open_in_editor: false,
            initially_expanded: expanded,
            row_count: rows,
        }
    }

    fn line(text: &str) -> ViewerUnifiedRow {
        ViewerUnifiedRow::Context(ViewerUnifiedSourceRow {
            old_line_number: Some(1),
            new_line_number: Some(1),
            code: ViewerCodeLine {
                text: text.to_owned(),
                spans: Vec::new(),
                omitted_character_count: None,
            },
        })
    }

    fn document(files: Vec<ViewerFileSummary>) -> DiffDocument {
        let mut document = DiffDocument::default();
        document.set_view(identity(1), ViewerRowContentId::from_digest([0; 32]), files);
        document
    }

    #[test]
    fn headers_and_expanded_rows_lay_out_in_file_order() {
        let document = document(vec![file(0, "a.rs", 3, true), file(1, "b.rs", 5, false)]);

        assert_eq!(document.row_count(), 1 + 3 + 1);
        assert_eq!(document.locate(0), Some((0, None)));
        assert_eq!(document.locate(3), Some((0, Some(2))));
        assert_eq!(document.locate(4), Some((1, None)));
        assert_eq!(document.locate(5), None);
        assert_eq!(document.header_row(1), Some(4));
    }

    #[test]
    fn selected_rows_name_each_expanded_file_s_source_rows_without_headers() {
        let document = document(vec![
            file(0, "a.rs", 3, true),
            file(1, "b.rs", 5, false),
            file(2, "c.rs", 4, true),
        ]);
        let selected = |first, last| {
            document
                .selected_rows(first, last)
                .into_iter()
                .map(|selection| (selection.path, selection.rows))
                .collect::<Vec<_>>()
        };

        // Rows: 0 a.rs, 1..=3 its rows, 4 b.rs folded, 5 c.rs, 6..=9 its rows.
        assert_eq!(
            selected(2, 7),
            [("a.rs".to_owned(), 1..3), ("c.rs".to_owned(), 0..2)]
        );
        assert_eq!(selected(4, 5), []);
        assert_eq!(
            selected(0, u64::MAX),
            [("a.rs".to_owned(), 0..3), ("c.rs".to_owned(), 0..4)]
        );
    }

    #[test]
    fn a_visible_range_asks_once_for_each_window_it_needs() {
        let mut document = document(vec![file(0, "a.rs", 130, true), file(1, "b.rs", 10, true)]);
        let now = Instant::now();

        let demands = document.take_demands(0, document.row_count() - 1, now);

        let ranges: Vec<_> = demands
            .iter()
            .map(|demand| {
                (
                    demand.file.as_str().to_owned(),
                    demand.range.start(),
                    demand.range.count(),
                )
            })
            .collect();
        assert_eq!(
            ranges,
            [
                ("file-0".to_owned(), 0, 64),
                ("file-0".to_owned(), 64, 64),
                ("file-0".to_owned(), 128, 2),
                ("file-1".to_owned(), 0, 10),
            ]
        );
        assert!(
            document.take_demands(0, 200, now).is_empty(),
            "loading windows are not asked for again"
        );
    }

    #[test]
    fn loaded_rows_replace_their_placeholders_and_folding_hides_them() {
        let mut document = document(vec![file(0, "a.rs", 2, true)]);
        let demand = document.take_demands(0, 10, Instant::now()).remove(0);

        document.apply_rows(
            &demand,
            WindowRows::Unified(vec![line("one"), line("two")]),
            1,
        );

        assert!(matches!(document.row(2), Some(DocumentRow::Unified { .. })));
        document.set_expanded(0, false);
        assert_eq!(document.row_count(), 1);
    }

    #[test]
    fn a_retryable_failure_is_asked_for_again_after_its_delay() {
        let mut document = document(vec![file(0, "a.rs", 2, true)]);
        let now = Instant::now();
        let demand = document.take_demands(0, 10, now).remove(0);

        document.fail_rows(&demand, "busy".to_owned(), true, now);

        assert!(matches!(
            document.row(1),
            Some(DocumentRow::Placeholder {
                failure: Some("busy"),
                ..
            })
        ));
        assert_eq!(document.take_demands(0, 10, now).len(), 0);
        let retry = document.next_retry().unwrap();
        assert_eq!(document.take_demands(0, 10, retry).len(), 1);
    }

    #[test]
    fn rows_of_another_view_are_dropped() {
        let mut document = document(vec![file(0, "a.rs", 1, true)]);
        let mut demand = document.take_demands(0, 10, Instant::now()).remove(0);
        demand.identity = identity(2);

        document.apply_rows(&demand, WindowRows::Unified(vec![line("one")]), 1);

        assert!(matches!(
            document.row(1),
            Some(DocumentRow::Placeholder { .. })
        ));
    }

    #[test]
    fn line_numbers_take_the_widest_loaded_window_of_their_file() {
        let mut document = document(vec![file(0, "a.rs", 130, true), file(1, "b.rs", 1, true)]);
        let demands = document.take_demands(0, document.row_count() - 1, Instant::now());
        assert_eq!(document.line_number_digits(0), 1);

        for (demand, digits) in demands.iter().zip([2, 4, 3, 6]) {
            let rows = vec![line("x"); demand.range.count() as usize];
            document.apply_rows(demand, WindowRows::Unified(rows), digits);
        }

        assert_eq!(document.line_number_digits(0), 4);
        assert_eq!(document.line_number_digits(1), 6);
    }
}
