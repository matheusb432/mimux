use std::path::PathBuf;

use gtl_parser::{
    DiffRowKind, ParseOptions, SyntaxLanguage,
    cancellation::ParseCancellation,
    index::{DiffRowLayout, ParsedDiffWindowRows},
};
use gtl_wire::terminal_diff::{
    File, Row, SnapshotBudget, SnapshotError, TerminalDiff,
    pages::{FileLayout, Manifest, PAGE_BYTES_MAX, RowWindow, SEARCH_BYTES_MAX},
};

use super::{
    read_terminal_diff::{self, ReadTerminalDiff, ReadTerminalDiffError},
    source_lines::DiffSourceLines,
};
use crate::ports::{DiffTextReader, GitClient, RepositoryPreferenceReader};

/// Immutable source and its compact navigation index, retained only while the reader is open.
pub struct TerminalPages {
    manifest: Manifest,
    files: Vec<Source>,
}

struct Source {
    path: PathBuf,
    lines: DiffSourceLines,
    visible: Vec<usize>,
}

#[derive(Clone, Default)]
pub struct PageCancellation(ParseCancellation);

impl PageCancellation {
    pub fn cancel(&self) {
        self.0.cancel();
    }
}

#[cqrsy::query]
pub fn execute(
    request: &OpenTerminalPages<'_>,
    git: &impl GitClient,
    preferences: &impl RepositoryPreferenceReader,
    texts: &impl DiffTextReader,
) -> Result<TerminalPages, ReadTerminalDiffError> {
    let full = request.full;
    let comparison =
        read_terminal_diff::capture(request.comparison, git, preferences, texts, full)?;
    gtl_stage_trace::mark!("scan.start");
    let mut files = Vec::new();
    let mut sources = Vec::new();
    let mut layouts = Vec::new();
    let mut bytes = 0_usize;
    for file in comparison.view.files {
        let status = crate::viewer::diff_view::viewer_file_status(file.status());
        if let Some(full_lines) = file.full_lines.as_ref()
            && !changed(&file.lines).eq(changed(full_lines))
        {
            return Err(ReadTerminalDiffError::Changed);
        }
        let lines = if full {
            file.full_lines.unwrap_or(file.lines)
        } else {
            file.lines
        };
        bytes = bytes.saturating_add(lines.retained_bytes());
        if bytes > gtl_wire::terminal_diff::SNAPSHOT_BYTES_MAX {
            return Err(SnapshotError::TooLarge.into());
        }
        let mut visible = Vec::new();
        let mut hunks = Vec::new();
        let mut line_number_max = 1;
        let mut previous_changed = false;
        for (index, line) in lines.index().unified_lines().iter().enumerate() {
            let text = lines.line(line.source_index);
            if text.len() > gtl_wire::terminal_diff::ROW_BYTES_MAX {
                return Err(SnapshotError::TooLarge.into());
            }
            if line.kind == DiffRowKind::Meta
                && ["index ", "--- ", "+++ ", "diff --git "]
                    .iter()
                    .any(|prefix| text.starts_with(prefix))
            {
                continue;
            }
            let changed = matches!(line.kind, DiffRowKind::Added | DiffRowKind::Removed);
            if (!full && line.kind == DiffRowKind::Hunk) || (full && changed && !previous_changed) {
                hunks.push(visible.len());
            }
            previous_changed = changed;
            for number in [line.old_line_number, line.new_line_number]
                .into_iter()
                .flatten()
            {
                line_number_max = line_number_max.max(number.into_inner());
            }
            visible.push(index);
        }
        layouts.push(FileLayout::try_new(visible.len(), hunks, line_number_max)?);
        sources.push(Source {
            path: file.path.to_path_buf(),
            lines,
            visible,
        });
        files.push(File {
            path: file.path.to_string_lossy().into_owned(),
            status,
            added: file.added.value(),
            removed: file.removed.value(),
            compact: Vec::new(),
            full: Vec::new(),
        });
    }
    gtl_stage_trace::mark!("scan.end");
    let summary = TerminalDiff::try_new(
        comparison.title,
        comparison.notes,
        comparison.checkout,
        comparison.commits,
        files,
    )?;
    Ok(TerminalPages {
        manifest: Manifest::try_new(summary, layouts)?,
        files: sources,
    })
}

fn changed(source: &DiffSourceLines) -> impl Iterator<Item = &str> {
    source
        .index()
        .unified_lines()
        .iter()
        .filter(|line| matches!(line.kind, DiffRowKind::Added | DiffRowKind::Removed))
        .map(|line| source.line(line.source_index))
}

pub struct OpenTerminalPages<'a> {
    pub comparison: &'a ReadTerminalDiff,
    pub full: bool,
}

impl TerminalPages {
    #[must_use]
    pub const fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    #[must_use]
    pub fn locate(
        &self,
        anchor: &gtl_wire::terminal_diff::pages::RowAnchor,
    ) -> Option<(usize, usize)> {
        let file = self
            .files
            .iter()
            .position(|file| file.path.to_string_lossy() == anchor.path)?;
        let source = &self.files[file];
        let row = source
            .visible
            .iter()
            .position(|&index| {
                let line = source.lines.index().unified_lines()[index];
                match (anchor.new_line_number, anchor.old_line_number) {
                    (Some(number), _) => line
                        .new_line_number
                        .is_some_and(|line| line.into_inner() == number),
                    (_, Some(number)) => line
                        .old_line_number
                        .is_some_and(|line| line.into_inner() == number),
                    _ => false,
                }
            })
            .unwrap_or(0);
        Some((file, row))
    }

    pub fn rows(
        &self,
        window: RowWindow,
        cancellation: &PageCancellation,
    ) -> Result<Vec<Row>, ReadTerminalDiffError> {
        let file = self
            .files
            .get(window.file())
            .ok_or(SnapshotError::Invalid)?;
        let positions = file
            .visible
            .get(window.start()..window.start() + window.count())
            .ok_or(SnapshotError::Invalid)?;
        let mut parser = file.lines.index().window_parser(
            ParseOptions::default(),
            SyntaxLanguage::from_path(&file.path),
        );
        let mut rows = Vec::new();
        let mut bytes = 0;
        let mut budget = SnapshotBudget::default();
        for positions in positions.chunk_by(|left, right| *left + 1 == *right) {
            let start = positions[0];
            let end = positions[positions.len() - 1] + 1;
            let parsed = parser
                .parse_range(
                    |position| file.lines.line(position),
                    start..end,
                    DiffRowLayout::Unified,
                    &cancellation.0,
                )
                .map_err(anyhow::Error::new)?;
            let ParsedDiffWindowRows::Unified(parsed) = parsed.rows else {
                return Err(SnapshotError::Invalid.into());
            };
            if !append_rows(&mut rows, &mut budget, &mut bytes, parsed)? {
                return Ok(rows);
            }
        }
        Ok(rows)
    }

    pub fn search(
        &self,
        query: &str,
        cancellation: &PageCancellation,
    ) -> Result<Vec<Vec<usize>>, ReadTerminalDiffError> {
        if query.is_empty() || query.len() > SEARCH_BYTES_MAX {
            return Err(SnapshotError::Invalid.into());
        }
        let needle = query.to_lowercase();
        self.files
            .iter()
            .map(|file| file.search(&needle, cancellation))
            .collect()
    }
}

impl Source {
    fn search(
        &self,
        needle: &str,
        cancellation: &PageCancellation,
    ) -> Result<Vec<usize>, ReadTerminalDiffError> {
        let mut matches = Vec::new();
        for (row, &position) in self.visible.iter().enumerate() {
            if cancellation.0.is_cancelled() {
                return Err(anyhow::anyhow!("terminal search cancelled").into());
            }
            let line = self.lines.index().unified_lines()[position];
            let text = self.lines.line(line.source_index);
            let text = if matches!(
                line.kind,
                DiffRowKind::Added | DiffRowKind::Removed | DiffRowKind::Context
            ) {
                gtl_parser::diff_line_body(text)
            } else {
                text
            };
            let text = if text.chars().any(char::is_control) {
                std::borrow::Cow::Owned(gtl_wire::terminal_diff::text::printable(text))
            } else {
                std::borrow::Cow::Borrowed(text)
            };
            if text.to_lowercase().contains(needle) {
                matches.push(row);
            }
        }
        Ok(matches)
    }
}

fn append_rows(
    rows: &mut Vec<Row>,
    budget: &mut SnapshotBudget,
    bytes: &mut usize,
    parsed: Vec<gtl_parser::DiffRow>,
) -> Result<bool, ReadTerminalDiffError> {
    for line in parsed {
        let row = read_terminal_diff::project_row(&line);
        let size = row.storage_bytes();
        if !rows.is_empty() && *bytes + size > PAGE_BYTES_MAX {
            return Ok(false);
        }
        budget.add_row(&row)?;
        *bytes += size;
        rows.push(row);
    }
    Ok(true)
}

impl TerminalPages {
    pub fn copy(
        &self,
        selection: &gtl_wire::terminal_diff::pages::CopySelection,
        cancellation: &PageCancellation,
    ) -> Result<String, ReadTerminalDiffError> {
        let mut output = SelectedText::default();
        for (index, &file) in selection.files().iter().enumerate() {
            let first = (index == 0).then_some(selection.start());
            let last = (index + 1 == selection.files().len()).then_some(selection.end());
            self.copy_file(file, first, last, cancellation, &mut output)?;
        }
        Ok(output.text)
    }

    fn copy_file(
        &self,
        file: usize,
        first: Option<gtl_wire::terminal_diff::pages::TextPosition>,
        last: Option<gtl_wire::terminal_diff::pages::TextPosition>,
        cancellation: &PageCancellation,
        output: &mut SelectedText,
    ) -> Result<(), ReadTerminalDiffError> {
        let source = self.files.get(file).ok_or(SnapshotError::Invalid)?;
        let start = first
            .and_then(|point| point.row.map(|row| row + 1))
            .unwrap_or(0);
        let end = last.map_or(source.visible.len() + 1, |point| {
            point.row.map_or(0, |row| row + 1) + 1
        });
        if start > end || end > source.visible.len() + 1 {
            return Err(SnapshotError::Invalid.into());
        }
        for entry in start..end {
            if cancellation.0.is_cancelled() {
                return Err(anyhow::anyhow!("terminal copy cancelled").into());
            }
            let text = self.copy_row(file, entry);
            let from = first
                .filter(|_| entry == start)
                .map_or(0, |point| point.byte);
            let to = last
                .filter(|_| entry + 1 == end)
                .map_or(text.len(), |point| point.byte);
            output.append(text.get(from..to).ok_or(SnapshotError::Invalid)?)?;
        }
        Ok(())
    }

    fn copy_row(&self, file: usize, entry: usize) -> String {
        if entry == 0 {
            let summary = &self.manifest.summary().files()[file];
            return format!(
                "{}  +{} -{}",
                gtl_wire::terminal_diff::text::printable(&summary.path),
                summary.added,
                summary.removed
            );
        }
        let file = &self.files[file];
        let line = file.lines.index().unified_lines()[file.visible[entry - 1]];
        let text = file.lines.line(line.source_index);
        let text = if matches!(
            line.kind,
            DiffRowKind::Added | DiffRowKind::Removed | DiffRowKind::Context
        ) {
            gtl_parser::diff_line_body(text)
        } else {
            text
        };
        gtl_wire::terminal_diff::text::printable(text)
    }
}

#[derive(Default)]
struct SelectedText {
    text: String,
    started: bool,
}
impl SelectedText {
    fn append(&mut self, text: &str) -> Result<(), ReadTerminalDiffError> {
        if self.text.len() + usize::from(self.started) + text.len()
            > gtl_wire::terminal_diff::pages::COPY_BYTES_MAX
        {
            return Err(ReadTerminalDiffError::SelectionTooLarge);
        }
        if self.started {
            self.text.push('\n');
        }
        self.text.push_str(text);
        self.started = true;
        Ok(())
    }
}
