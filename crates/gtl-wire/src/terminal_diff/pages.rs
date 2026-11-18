//! Demand-loaded rows from one immutable terminal comparison.

use super::{BATCH_ROWS_MAX, SNAPSHOT_FILES_MAX, SNAPSHOT_ROWS_MAX, SnapshotError, TerminalDiff};

pub const PAGE_BYTES_MAX: usize = 4 * 1024 * 1024;
pub const SESSION_COUNT_MAX: usize = 4;
pub const SEARCH_BYTES_MAX: usize = 4096;
pub const COPY_BYTES_MAX: usize = 64 * 1024;
pub const BATCH_ENTRIES_MAX: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPosition {
    pub row: Option<usize>,
    pub byte: usize,
}

/// Files are in display order; `None` row positions address a file header.
#[derive(Clone, Debug)]
pub struct CopySelection {
    files: Vec<usize>,
    start: TextPosition,
    end: TextPosition,
}

impl CopySelection {
    pub fn try_new(
        files: Vec<usize>,
        start: TextPosition,
        end: TextPosition,
    ) -> Result<Self, SnapshotError> {
        let mut unique = std::collections::HashSet::new();
        if files.is_empty()
            || files.len() > SNAPSHOT_FILES_MAX
            || files
                .iter()
                .any(|&file| file >= SNAPSHOT_FILES_MAX || !unique.insert(file))
            || start.row.is_some_and(|row| row >= SNAPSHOT_ROWS_MAX)
            || end.row.is_some_and(|row| row >= SNAPSHOT_ROWS_MAX)
            || start.byte > super::ROW_BYTES_MAX * 6
            || end.byte > super::ROW_BYTES_MAX * 6
            || (files.len() == 1 && start > end)
        {
            return Err(SnapshotError::Invalid);
        }
        Ok(Self { files, start, end })
    }
    #[must_use]
    pub fn files(&self) -> &[usize] {
        &self.files
    }
    #[must_use]
    pub const fn start(&self) -> TextPosition {
        self.start
    }
    #[must_use]
    pub const fn end(&self) -> TextPosition {
        self.end
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowAnchor {
    pub path: String,
    pub old_line_number: Option<u32>,
    pub new_line_number: Option<u32>,
}

/// Navigation metadata, with ascending hunk positions inside the visible rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLayout {
    rows: usize,
    hunks: Vec<usize>,
    line_number_max: u32,
}

impl FileLayout {
    pub fn try_new(
        rows: usize,
        hunks: Vec<usize>,
        line_number_max: u32,
    ) -> Result<Self, SnapshotError> {
        if rows > SNAPSHOT_ROWS_MAX {
            return Err(SnapshotError::TooLarge);
        }
        if hunks.iter().any(|&row| row >= rows) || hunks.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(SnapshotError::Invalid);
        }
        Ok(Self {
            rows,
            hunks,
            line_number_max,
        })
    }

    #[must_use]
    pub const fn rows(&self) -> usize {
        self.rows
    }
    #[must_use]
    pub fn hunks(&self) -> &[usize] {
        &self.hunks
    }
    #[must_use]
    pub const fn line_number_max(&self) -> u32 {
        self.line_number_max
    }
}

/// A bounded window in the manifest's file order and visible row coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowWindow {
    file: usize,
    start: usize,
    count: usize,
}

impl RowWindow {
    pub fn try_new(file: usize, start: usize, count: usize) -> Result<Self, SnapshotError> {
        if file >= SNAPSHOT_FILES_MAX
            || count == 0
            || count > BATCH_ROWS_MAX
            || start.saturating_add(count) > SNAPSHOT_ROWS_MAX
        {
            return Err(SnapshotError::Invalid);
        }
        Ok(Self { file, start, count })
    }
    #[must_use]
    pub const fn file(self) -> usize {
        self.file
    }
    #[must_use]
    pub const fn start(self) -> usize {
        self.start
    }
    #[must_use]
    pub const fn count(self) -> usize {
        self.count
    }
}

/// File summaries and navigation for one context density; no offscreen row text.
pub struct Manifest {
    summary: TerminalDiff,
    layouts: Vec<FileLayout>,
}

impl Manifest {
    pub fn try_new(summary: TerminalDiff, layouts: Vec<FileLayout>) -> Result<Self, SnapshotError> {
        if summary.files().len() != layouts.len()
            || summary
                .files()
                .iter()
                .any(|file| !file.compact.is_empty() || !file.full.is_empty())
        {
            return Err(SnapshotError::Invalid);
        }
        if layouts.iter().map(FileLayout::rows).sum::<usize>() > SNAPSHOT_ROWS_MAX {
            return Err(SnapshotError::TooLarge);
        }
        Ok(Self { summary, layouts })
    }
    #[must_use]
    pub const fn summary(&self) -> &TerminalDiff {
        &self.summary
    }
    #[must_use]
    pub fn layouts(&self) -> &[FileLayout] {
        &self.layouts
    }
    #[must_use]
    pub fn into_parts(self) -> (TerminalDiff, Vec<FileLayout>) {
        (self.summary, self.layouts)
    }
}
