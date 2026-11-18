use std::{collections::BTreeMap, ops::Range};

use gtl_wire::terminal_diff::{Row, RowKind};

use super::{
    document::{Document, FileIndex},
    gutter::Gutter,
    motion::Direction,
    theme::RowMarkers,
    wrap::LineWrapper,
};

const PROGRESS_STEPS_PER_ENTRY: usize = 1024;

pub(super) struct Entry {
    pub file: FileIndex,
    pub row_index: Option<usize>,
    pub index: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Scroll {
    pub entry: usize,
    pub part: Option<usize>,
    pub direction: Direction,
    pub rows: usize,
}

struct FileEntries {
    file: FileIndex,
    source_indices: Option<Vec<usize>>,
}

/// File ranges locate unloaded rows without allocating an entry for every source line.
/// A layout covers a contiguous range of the document's files: all of them, or the one file a
/// one-file diff shows, which bounds every motion, search, and selection to that range.
#[derive(Default)]
pub(super) struct Layout {
    /// The document position of the first laid-out file.
    first_file: usize,
    files: Vec<FileEntries>,
    count: usize,
    measured: BTreeMap<usize, Vec<usize>>,
    file_starts: Vec<usize>,
    hunk_starts: Vec<usize>,
    screen_rows: usize,
    heights: Heights,
    width: usize,
    wrap: bool,
    full: bool,
    headers: Vec<String>,
    gutters: Vec<Gutter>,
    pub waiting: Option<usize>,
    pub pending_scroll: Option<Scroll>,
}

pub(super) struct Anchor {
    path: String,
    line: Option<LineAnchor>,
    row: Option<usize>,
    full: bool,
}

#[derive(Clone, Copy)]
struct LineAnchor {
    kind: RowKind,
    old_line_number: Option<u32>,
    new_line_number: Option<u32>,
}

impl LineAnchor {
    fn new(row: &Row) -> Self {
        Self {
            kind: row.kind,
            old_line_number: row.old_line_number,
            new_line_number: row.new_line_number,
        }
    }
    fn matches(self, row: &Row) -> bool {
        row.kind == self.kind
            && match (self.new_line_number, self.old_line_number) {
                (Some(new), _) => row.new_line_number == Some(new),
                (None, Some(old)) => row.old_line_number == Some(old),
                (None, None) => false,
            }
    }
}

impl Layout {
    pub fn new(
        document: &Document,
        files: Range<usize>,
        width: usize,
        wrap: bool,
        full: bool,
        row_markers: RowMarkers,
    ) -> Self {
        let mut layout = Self {
            first_file: files.start,
            width,
            wrap,
            full: document.pages.as_ref().map_or(full, |pages| pages.full),
            ..Self::default()
        };
        for (file_index, file) in document.files().skip(files.start).take(files.len()) {
            layout.file_starts.push(layout.count);
            layout.count += 1;
            layout
                .headers
                .push(format!("{}  +{} -{}", file.path, file.added, file.removed));
            let source_indices = layout.append_file_rows(document, file_index, row_markers);
            layout.files.push(FileEntries {
                file: file_index,
                source_indices,
            });
        }
        layout.screen_rows = layout.count;
        layout.heights = Heights::new(layout.count);
        layout
    }

    fn append_file_rows(
        &mut self,
        document: &Document,
        file: FileIndex,
        row_markers: RowMarkers,
    ) -> Option<Vec<usize>> {
        if let Some(remote) = document.remote_layout(file) {
            self.gutters.push(Gutter::with_maximum(
                remote.line_number_max(),
                self.width,
                row_markers,
            ));
            self.hunk_starts
                .extend(remote.hunks().iter().map(|row| self.count + row));
            self.count += remote.rows();
            return None;
        }
        let rows = document.file(file).rows(self.full);
        self.gutters
            .push(Gutter::new(rows, self.width, row_markers));
        let (indices, hunks) = local_entries(rows, self.full, self.count);
        self.hunk_starts.extend(hunks);
        self.count += indices.len();
        Some(indices)
    }

    pub fn entry(&self, index: usize) -> Entry {
        let file = self.file_starts.partition_point(|&start| start <= index) - 1;
        let row_index = index.checked_sub(self.file_starts[file] + 1).map(|row| {
            self.files[file]
                .source_indices
                .as_ref()
                .map_or(row, |indices| indices[row])
        });
        Entry {
            file: self.files[file].file,
            row_index,
            index,
        }
    }

    #[cfg(any(test, feature = "benchmark-support"))]
    pub const fn len(&self) -> usize {
        self.count
    }
    pub fn entries(&self) -> impl Iterator<Item = Entry> {
        (0..self.count).map(|index| self.entry(index))
    }
    fn height(&self, index: usize) -> usize {
        1 + self.heights.known.get(&index).copied().unwrap_or(0)
    }

    fn measure(&mut self, document: &Document, index: usize, wrapping: &mut LineWrapper) -> bool {
        let entry = self.entry(index);
        let source = self.source(document, &entry);
        if entry.row_index.is_some() && source.is_none() {
            self.waiting = Some(index);
            return false;
        }
        if self.measured.contains_key(&index) {
            return true;
        }
        let wraps = self.wrap
            && source.is_none_or(|row| {
                matches!(
                    row.kind,
                    RowKind::Context | RowKind::Added | RowKind::Removed
                )
            });
        let gutter = if entry.row_index.is_some() {
            self.gutter(entry.file).width()
        } else {
            0
        };
        let starts = if wraps {
            wrapping.continuation_starts(
                self.text(document, &entry),
                self.width.saturating_sub(gutter).max(1),
            )
        } else {
            Vec::new()
        };
        let extra = (starts.len() + 1).saturating_sub(self.height(index));
        self.heights.add(index, extra);
        self.screen_rows += extra;
        self.measured.insert(index, starts);
        true
    }

    pub fn prepare_view(&mut self, document: &Document, offset: usize, rows: usize) {
        let Some(first) = self.entry_index_at(offset) else {
            return;
        };
        let mut wrapping = LineWrapper::default();
        let mut start = self.screen_start(first);
        for index in first..self.count {
            if start >= offset.saturating_add(rows) {
                break;
            }
            if !self.measure(document, index, &mut wrapping) {
                break;
            }
            start += self.height(index);
        }
    }

    pub fn scroll(
        &mut self,
        document: &Document,
        offset: usize,
        direction: Direction,
        rows: usize,
    ) -> usize {
        let Some(index) = self.entry_index_at(offset) else {
            return 0;
        };
        self.scroll_from(
            document,
            Scroll {
                entry: index,
                part: Some(offset - self.screen_start(index)),
                direction,
                rows,
            },
        )
    }

    pub fn scroll_from(&mut self, document: &Document, mut cursor: Scroll) -> usize {
        self.pending_scroll = None;
        if cursor.entry >= self.count {
            return 0;
        }
        let mut wrapping = LineWrapper::default();
        loop {
            let index = cursor.entry;
            if !self.measure(document, index, &mut wrapping) {
                self.pending_scroll = Some(cursor);
                return self.screen_start(index);
            }
            let part = cursor.part.unwrap_or_else(|| self.height(index) - 1);
            let (remaining, at_edge) = match cursor.direction {
                Direction::Forward => (self.height(index) - part - 1, index + 1 == self.count),
                Direction::Backward => (part, index == 0),
            };
            if cursor.rows <= remaining || at_edge {
                return self.screen_start(index)
                    + cursor.direction.step(part, cursor.rows.min(remaining));
            }
            cursor.rows -= remaining + 1;
            match cursor.direction {
                Direction::Forward => {
                    cursor.entry += 1;
                    cursor.part = Some(0);
                }
                Direction::Backward => {
                    cursor.entry -= 1;
                    cursor.part = None;
                }
            }
        }
    }

    pub fn prune(&mut self, document: &Document) {
        if document.pages.is_none() {
            return;
        }
        let starts = &self.file_starts;
        let files = &self.files;
        self.measured.retain(|&index, _| {
            let file = starts.partition_point(|&start| start <= index) - 1;
            index
                .checked_sub(starts[file] + 1)
                .is_none_or(|row| document.row(files[file].file, row, self.full).is_some())
        });
    }

    pub fn end_offset(&mut self, document: &Document, rows: usize) -> usize {
        let Some(last) = self.count.checked_sub(1) else {
            return 0;
        };
        if !self.measure(document, last, &mut LineWrapper::default()) {
            return self
                .screen_start(last)
                .saturating_sub(rows.saturating_sub(1));
        }
        self.scroll(
            document,
            self.screen_rows - 1,
            Direction::Backward,
            rows.saturating_sub(1),
        )
    }

    pub fn screen_start(&self, index: usize) -> usize {
        self.heights.prefix(index)
    }
    pub const fn progress_total(&self) -> usize {
        self.count * PROGRESS_STEPS_PER_ENTRY
    }
    pub fn progress(&self, offset: usize) -> usize {
        let Some(index) = self.entry_index_at(offset) else {
            return self.progress_total();
        };
        index * PROGRESS_STEPS_PER_ENTRY
            + (offset - self.screen_start(index)) * PROGRESS_STEPS_PER_ENTRY / self.height(index)
    }
    pub fn ratio_offset(
        &mut self,
        document: &Document,
        numerator: usize,
        denominator: usize,
    ) -> usize {
        if self.count == 0 {
            return 0;
        }
        let denominator = denominator.max(1);
        let scaled = numerator.min(denominator) * self.count;
        let index = (scaled / denominator).min(self.count - 1);
        self.measure(document, index, &mut LineWrapper::default());
        self.screen_start(index) + scaled % denominator * self.height(index) / denominator
    }
    #[cfg(test)]
    fn visible_entries(&self, offset: usize, rows: usize) -> Range<usize> {
        let start = self.entry_index_at(offset).unwrap_or(0);
        let end = self
            .entry_index_at(offset.saturating_add(rows.saturating_sub(1)))
            .map_or(self.count, |index| index + 1);
        start..end
    }
    pub fn file_starts(&self) -> &[usize] {
        &self.file_starts
    }
    pub fn hunk_starts(&self) -> &[usize] {
        &self.hunk_starts
    }
    /// The entry of `file`'s header row, when the layout covers that file.
    pub fn file_entry(&self, file: FileIndex) -> Option<usize> {
        file.get()
            .checked_sub(self.first_file)
            .and_then(|slot| self.file_starts.get(slot))
            .copied()
    }
    pub fn file_start(&self, file: FileIndex) -> Option<usize> {
        self.file_entry(file).map(|index| self.screen_start(index))
    }
    /// The slot of a laid-out file in the layout's per-file tables.
    const fn slot(&self, file: FileIndex) -> usize {
        file.get() - self.first_file
    }
    pub const fn screen_rows(&self) -> usize {
        self.screen_rows
    }
    pub fn gutter(&self, file: FileIndex) -> Gutter {
        self.gutters[self.slot(file)]
    }
    pub fn entry_at(&self, offset: usize) -> Option<Entry> {
        self.entry_index_at(offset).map(|index| self.entry(index))
    }
    pub fn entry_index_at(&self, offset: usize) -> Option<usize> {
        (offset < self.screen_rows).then(|| self.heights.at(offset))
    }
    pub fn source<'a>(&self, document: &'a Document, entry: &Entry) -> Option<&'a Row> {
        entry
            .row_index
            .and_then(|row| document.row(entry.file, row, self.full))
    }
    pub fn text<'a>(&'a self, document: &'a Document, entry: &Entry) -> &'a str {
        match entry.row_index {
            None => &self.headers[self.slot(entry.file)],
            Some(_) => self
                .source(document, entry)
                .map_or("Loading…", |row| row.text.as_str()),
        }
    }
    pub fn visible_range(&self, document: &Document, entry: &Entry, offset: usize) -> Range<usize> {
        if entry.row_index.is_some() && self.source(document, entry).is_none() {
            return 0..self.text(document, entry).len();
        }
        let starts = self
            .measured
            .get(&entry.index)
            .map_or(&[][..], Vec::as_slice);
        let part = offset
            .saturating_sub(self.screen_start(entry.index))
            .min(starts.len());
        part.checked_sub(1).map_or(0, |part| starts[part])
            ..starts
                .get(part)
                .copied()
                .unwrap_or_else(|| self.text(document, entry).len())
    }
    pub fn anchor(&self, document: &Document, offset: usize) -> Option<Anchor> {
        let entry = self.entry_at(offset)?;
        let source = self.source(document, &entry);
        let source = if source.is_some_and(|row| row.kind == RowKind::Hunk) {
            (entry.index + 1..self.count)
                .map(|index| self.entry(index))
                .take_while(|candidate| candidate.file == entry.file)
                .map_while(|candidate| self.source(document, &candidate))
                .find(|row| row.old_line_number.is_some() || row.new_line_number.is_some())
        } else {
            source
        };
        Some(Anchor {
            path: document.file(entry.file).path.clone(),
            line: source.map(LineAnchor::new),
            row: entry.row_index,
            full: self.full,
        })
    }
    pub fn locate(&self, document: &Document, anchor: &Anchor) -> Option<usize> {
        let file = document.file_index(&anchor.path)?;
        let start = self.file_entry(file)?;
        let loaded = document
            .pages
            .as_ref()
            .zip(anchor.line)
            .and_then(|(pages, line)| {
                pages.locate(document.source_file(file), |row| line.matches(row))
            });
        if let Some(remote) = document.remote_layout(file) {
            if let Some(row) = loaded {
                return Some(self.screen_start(start + 1 + row));
            }
            let row = anchor
                .row
                .filter(|&row| anchor.full == self.full && row < remote.rows());
            return Some(self.screen_start(start + row.map_or(0, |row| row + 1)));
        }
        self.entries()
            .find(|entry| {
                entry.file == file
                    && self
                        .source(document, entry)
                        .zip(anchor.line)
                        .is_some_and(|(row, line)| line.matches(row))
            })
            .map(|entry| self.screen_start(entry.index))
            .or_else(|| self.file_start(file))
    }

    pub fn remote_anchor(
        &self,
        document: &Document,
        offset: usize,
    ) -> Option<gtl_wire::terminal_diff::pages::RowAnchor> {
        let pages = document.pages.as_ref()?;
        let anchor = self.anchor(document, offset)?;
        let file = document.file_index(&anchor.path)?;
        Some(gtl_wire::terminal_diff::pages::RowAnchor {
            path: pages.paths[document.source_file(file)].clone(),
            old_line_number: anchor.line.and_then(|line| line.old_line_number),
            new_line_number: anchor.line.and_then(|line| line.new_line_number),
        })
    }
}

/// Sparse prefix sums allocate only where visited rows add wrapped screen lines.
#[derive(Default)]
struct Heights {
    rows: usize,
    extra: BTreeMap<usize, usize>,
    known: BTreeMap<usize, usize>,
}
impl Heights {
    fn new(rows: usize) -> Self {
        Self {
            rows,
            extra: BTreeMap::new(),
            known: BTreeMap::new(),
        }
    }
    fn prefix(&self, mut end: usize) -> usize {
        let mut sum = end;
        while end > 0 {
            sum += self.extra.get(&end).copied().unwrap_or(0);
            end &= end - 1;
        }
        sum
    }
    fn add(&mut self, index: usize, rows: usize) {
        if rows == 0 {
            return;
        }
        *self.known.entry(index).or_default() += rows;
        let mut index = index + 1;
        while index <= self.rows {
            *self.extra.entry(index).or_default() += rows;
            index += index.isolate_lowest_one();
        }
    }
    fn at(&self, offset: usize) -> usize {
        let mut index = 0;
        let mut sum = 0;
        let mut step = (self.rows + 1).next_power_of_two();
        while step > 0 {
            let next = index + step;
            let width = next.isolate_lowest_one() + self.extra.get(&next).copied().unwrap_or(0);
            if next <= self.rows && sum + width <= offset {
                sum += width;
                index = next;
            }
            step >>= 1;
        }
        index
    }
}
fn visible_row(row: &Row) -> bool {
    row.kind != RowKind::Meta
        || !["index ", "--- ", "+++ ", "diff --git "]
            .iter()
            .any(|prefix| row.text.starts_with(prefix))
}

fn local_entries(rows: &[Row], full: bool, start: usize) -> (Vec<usize>, Vec<usize>) {
    let mut indices = Vec::new();
    let mut hunks = Vec::new();
    let mut previous_changed = false;
    for (row_index, row) in rows.iter().enumerate().filter(|(_, row)| visible_row(row)) {
        let changed = matches!(row.kind, RowKind::Added | RowKind::Removed);
        if (!full && row.kind == RowKind::Hunk) || (full && changed && !previous_changed) {
            hunks.push(start + indices.len());
        }
        previous_changed = changed;
        indices.push(row_index);
    }
    (indices, hunks)
}

#[cfg(test)]
mod tests {
    use gtl_wire::terminal_diff::{File, TerminalCommits, TerminalDiff};
    use unicode_width::UnicodeWidthStr as _;

    use super::*;

    fn file(path: &str, texts: &[&str], line_number_max: u32) -> File {
        File {
            status: gtl_wire::viewer::ViewerFileStatus::Modified,
            path: path.into(),
            added: 0,
            removed: 0,
            compact: texts
                .iter()
                .zip((1..=line_number_max).rev())
                .map(|(text, line_number)| Row {
                    kind: RowKind::Context,
                    text: (*text).into(),
                    old_line_number: Some(line_number),
                    new_line_number: Some(line_number),
                    syntax: Vec::new(),
                })
                .collect(),
            full: Vec::new(),
        }
    }

    fn document(files: Vec<File>) -> Document {
        Document::from(
            TerminalDiff::try_new(
                String::new(),
                Vec::new(),
                None,
                TerminalCommits::default(),
                files,
            )
            .unwrap(),
        )
    }

    #[test]
    fn wrapping_preserves_whitespace_and_graphemes() {
        let document = document(vec![file(
            "code.rs",
            &[
                "  界e\u{301}👩‍💻 end",
                "",
                "short",
                "        let rows = items.iter().map(|item| ListItem::new(item.clone()));",
                "    configuration_value_with_a_suffix_wider_than_the_row = 1;",
            ],
            5,
        )]);
        for markers in [RowMarkers::Hidden, RowMarkers::Shown] {
            for (width, wrap) in (8..=48)
                .map(|width| (width, true))
                .chain([(100, true), (10, false)])
            {
                let mut layout = Layout::new(
                    &document,
                    0..document.file_count(),
                    width,
                    wrap,
                    false,
                    markers,
                );
                layout.prepare_view(&document, 0, usize::MAX);
                assert_layout_source(&document, &layout, width, wrap);
            }
        }
    }

    #[test]
    fn each_file_sizes_its_gutter_for_its_own_line_numbers() {
        let document = document(vec![
            file("short.rs", &["value"], 9),
            file("long.rs", &["value"], 12_345),
        ]);
        for (width, markers, expected) in [
            (43, RowMarkers::Hidden, [2, 6]),
            (43, RowMarkers::Shown, [4, 8]),
            (60, RowMarkers::Hidden, [4, 12]),
            (60, RowMarkers::Shown, [6, 14]),
        ] {
            let layout = Layout::new(
                &document,
                0..document.file_count(),
                width,
                true,
                false,
                markers,
            );
            assert_eq!(
                [0, 1].map(|file| layout.gutter(FileIndex::new(file)).width()),
                expected,
                "{width} {markers:?}"
            );
        }
    }

    fn assert_layout_source(document: &Document, layout: &Layout, width: usize, wrap: bool) {
        for (index, entry) in layout.entries().enumerate().skip(1) {
            let end = layout.screen_start(index + 1);
            let pieces = (layout.screen_start(index)..end)
                .map(|offset| {
                    &layout.text(document, &entry)[layout.visible_range(document, &entry, offset)]
                })
                .collect::<Vec<_>>();
            assert_eq!(pieces.concat(), layout.text(document, &entry));
            if wrap {
                let code_width = width - layout.gutter(entry.file).width();
                assert!(pieces.iter().all(|piece| piece.width() <= code_width));
            } else {
                assert_eq!(pieces.len(), 1);
            }
        }
    }

    #[test]
    fn large_documents_wrap_only_the_rows_reached_by_the_viewport() {
        let texts = vec![
            "    let rendered = render(\"café 界 👩‍💻\").with_context(\"source\");";
            50_000
        ];
        let document = document(vec![file("code.rs", &texts, 50_000)]);
        let mut layout = Layout::new(
            &document,
            0..document.file_count(),
            40,
            true,
            false,
            RowMarkers::Hidden,
        );
        assert!(layout.measured.is_empty());
        layout.prepare_view(&document, 0, 12);
        let measured = |layout: &Layout| layout.measured.len();
        assert!(measured(&layout) <= 12);
        let end = layout.end_offset(&document, 12);
        layout.prepare_view(&document, end, 12);
        assert!(measured(&layout) <= 24);
        assert_eq!(layout.visible_entries(end, 12).end, layout.len());
        let count = measured(&layout);
        layout.prepare_view(&document, 0, 12);
        layout.prepare_view(&document, end, 12);
        assert_eq!(measured(&layout), count);
    }

    #[test]
    fn lazy_navigation_matches_complete_wrapping_in_both_directions() {
        let texts = [
            "short",
            "",
            "    let rendered = render(\"café 界 e\u{301} 👩‍💻\").with_context(\"source\");",
        ]
        .repeat(40);
        let document = document(vec![
            file("first.rs", &texts, 120),
            file("last.rs", &texts, 120),
        ]);
        let view = |layout: &Layout, offset: usize| {
            (offset..offset + 12)
                .map(|screen| {
                    layout
                        .entry_at(screen)
                        .map(|entry| (entry.index, layout.visible_range(&document, &entry, screen)))
                })
                .collect::<Vec<_>>()
        };
        for (wrap, width) in [false, true]
            .into_iter()
            .flat_map(|wrap| [22, 43, 98].map(|width| (wrap, width)))
        {
            let mut complete = Layout::new(
                &document,
                0..document.file_count(),
                width,
                wrap,
                false,
                RowMarkers::Hidden,
            );
            complete.prepare_view(&document, 0, usize::MAX);
            let mut lazy = Layout::new(
                &document,
                0..document.file_count(),
                width,
                wrap,
                false,
                RowMarkers::Hidden,
            );
            let mut expected = complete.end_offset(&document, 12);
            let mut offset = lazy.end_offset(&document, 12);
            for (direction, rows) in [
                (Direction::Backward, 0),
                (Direction::Backward, 1),
                (Direction::Backward, 37),
                (Direction::Forward, 17),
                (Direction::Backward, 89),
                (Direction::Forward, 5000),
                (Direction::Backward, 5000),
                (Direction::Forward, 37),
            ] {
                offset = lazy.scroll(&document, offset, direction, rows);
                expected = complete.scroll(&document, expected, direction, rows);
                lazy.prepare_view(&document, offset, 12);
                assert_eq!(view(&lazy, offset), view(&complete, expected));
            }
        }
    }

    #[test]
    fn scroll_progress_keeps_its_position_when_other_rows_are_measured() {
        let text = "long source line with a unicode identifier 界 ".repeat(80);
        let document = document(vec![file("code.rs", &[&text, &text, &text], 3)]);
        let mut layout = Layout::new(
            &document,
            0..document.file_count(),
            40,
            true,
            false,
            RowMarkers::Hidden,
        );
        let offset = layout.ratio_offset(&document, 5, 8);
        let entry = layout.entry_at(offset).unwrap().index;
        let part = offset - layout.screen_start(entry);
        let progress = layout.progress(offset);
        assert_eq!(entry, 2);
        assert!(part > 0);
        assert!(layout.progress(offset + 12) < layout.progress_total());
        layout.prepare_view(&document, offset, 12);
        layout.prepare_view(&document, 0, usize::MAX);
        assert_eq!(layout.progress(layout.screen_start(entry) + part), progress);
        let end = layout.end_offset(&document, 12);
        assert_eq!(layout.progress(end + 12), layout.progress_total());
    }
}
