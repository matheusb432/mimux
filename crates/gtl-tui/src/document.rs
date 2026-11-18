use std::cmp::Reverse;

use gtl_models::{diffs::CommitId, settings::DiffFilesSort};
pub(super) use gtl_wire::terminal_diff::text::printable;
use gtl_wire::{
    terminal_diff::{
        File, Row, TerminalChanges, TerminalCheckout, TerminalDiff, TerminalDiffParts,
        text::append_grapheme,
    },
    viewer::{ViewerCodeSpan, ViewerCommitSummary},
};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation as _};

const SYNTAX_BOUNDARY_CONTEXT_BYTES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct FileIndex(usize);

impl FileIndex {
    #[cfg(test)]
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CommitIndex(usize);

impl CommitIndex {
    pub const fn get(self) -> usize {
        self.0
    }
}

/// What the files show, naming a shown commit by its place in the commits list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ShownChanges {
    #[default]
    Comparison,
    Commit(CommitIndex),
    Uncommitted,
}

/// A comparison whose title, notes, commit messages, paths, and rows are safe to print to a
/// terminal.
#[derive(Default)]
pub(super) struct Document {
    title: String,
    notes: Vec<String>,
    checkout: Option<TerminalCheckout>,
    commits: Vec<ViewerCommitSummary>,
    shown: ShownChanges,
    files: Vec<File>,
    path_ranks: Vec<usize>,
    added: u64,
    removed: u64,
    pub pages: Option<super::paging::Pages>,
    pub initial_position: Option<(usize, usize)>,
}

impl From<TerminalDiff> for Document {
    fn from(diff: TerminalDiff) -> Self {
        let TerminalDiffParts {
            title,
            notes,
            checkout,
            commits,
            mut files,
        } = diff.into_parts();
        let (mut commits, shown) = commits.into_parts();
        let shown = match shown {
            TerminalChanges::Comparison => ShownChanges::Comparison,
            TerminalChanges::Commit(id) => commits
                .iter()
                .position(|commit| commit.id == id)
                .map_or(ShownChanges::Comparison, |index| {
                    ShownChanges::Commit(CommitIndex(index))
                }),
            TerminalChanges::Uncommitted => ShownChanges::Uncommitted,
        };
        for commit in &mut commits {
            sanitize_commit(commit);
        }
        for file in &mut files {
            file.path = printable(&file.path);
            for row in file.compact.iter_mut().chain(&mut file.full) {
                sanitize_row(row);
            }
        }
        let (added, removed) = files.iter().fold((0_u64, 0_u64), |(added, removed), file| {
            (
                added.saturating_add(file.added),
                removed.saturating_add(file.removed),
            )
        });
        Self {
            title: printable(&title),
            notes: notes.iter().map(|note| printable(note)).collect(),
            checkout,
            commits,
            shown,
            path_ranks: (0..files.len()).collect(),
            files,
            added,
            removed,
            pages: None,
            initial_position: None,
        }
    }
}

pub(super) fn sanitize_commit(commit: &mut ViewerCommitSummary) {
    commit.subject = printable(&commit.subject);
    commit.body = commit
        .body
        .trim_end()
        .lines()
        .map(printable)
        .collect::<Vec<_>>()
        .join("\n");
}

impl Document {
    pub fn row(&self, file: FileIndex, index: usize, full: bool) -> Option<&Row> {
        match &self.pages {
            Some(pages) => pages.row(self.path_ranks[file.0], index),
            None => self.file(file).rows(full).get(index),
        }
    }

    pub fn remote_layout(
        &self,
        file: FileIndex,
    ) -> Option<&gtl_wire::terminal_diff::pages::FileLayout> {
        self.pages
            .as_ref()
            .map(|pages| &pages.layouts[self.path_ranks[file.0]])
    }

    pub fn source_file(&self, file: FileIndex) -> usize {
        self.path_ranks[file.0]
    }

    pub fn display_file(&self, source: usize) -> Option<FileIndex> {
        self.path_ranks
            .iter()
            .position(|&rank| rank == source)
            .map(FileIndex)
    }
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    pub const fn checkout(&self) -> Option<&TerminalCheckout> {
        self.checkout.as_ref()
    }

    pub fn commit(&self, index: CommitIndex) -> &ViewerCommitSummary {
        &self.commits[index.0]
    }

    /// The comparison's commits, newest first.
    pub fn commit_ids(&self) -> impl ExactSizeIterator<Item = &CommitId> {
        self.commits.iter().map(|commit| &commit.id)
    }

    /// The commit whose own changes the files show instead of the whole comparison's.
    pub const fn selected_commit(&self) -> Option<CommitIndex> {
        match self.shown {
            ShownChanges::Commit(index) => Some(index),
            ShownChanges::Comparison | ShownChanges::Uncommitted => None,
        }
    }

    pub const fn shows_uncommitted(&self) -> bool {
        matches!(self.shown, ShownChanges::Uncommitted)
    }

    pub fn changes(&self) -> TerminalChanges {
        match self.shown {
            ShownChanges::Comparison => TerminalChanges::Comparison,
            ShownChanges::Commit(index) => TerminalChanges::Commit(self.commit(index).id.clone()),
            ShownChanges::Uncommitted => TerminalChanges::Uncommitted,
        }
    }

    /// The selected commit, or else the newest one, as the viewer's push targets.
    pub fn push_commit(&self) -> Option<CommitIndex> {
        self.selected_commit()
            .or_else(|| (!self.commits.is_empty()).then_some(CommitIndex(0)))
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn file(&self, index: FileIndex) -> &File {
        &self.files[index.0]
    }

    pub fn files(&self) -> impl Iterator<Item = (FileIndex, &File)> {
        self.files
            .iter()
            .enumerate()
            .map(|(index, file)| (FileIndex(index), file))
    }

    /// Orders files as the viewer's Files panel does: the server's path order, or most added
    /// plus removed lines first with ties in path order.
    pub fn sort_files(&mut self, sort: DiffFilesSort) {
        let mut ranked = std::mem::take(&mut self.files)
            .into_iter()
            .zip(std::mem::take(&mut self.path_ranks))
            .collect::<Vec<_>>();
        match sort {
            DiffFilesSort::Path => ranked.sort_by_key(|(_, rank)| *rank),
            DiffFilesSort::Changes => ranked.sort_by_key(|(file, rank)| {
                (Reverse(file.added.saturating_add(file.removed)), *rank)
            }),
        }
        (self.files, self.path_ranks) = ranked.into_iter().unzip();
    }

    pub fn file_index(&self, path: &str) -> Option<FileIndex> {
        self.files
            .iter()
            .position(|file| file.path == path)
            .map(FileIndex)
    }

    pub const fn added(&self) -> u64 {
        self.added
    }

    pub const fn removed(&self) -> u64 {
        self.removed
    }
}

pub(super) fn sanitize_row(row: &mut Row) {
    if row.text.bytes().all(|byte| matches!(byte, b' '..=b'~')) {
        return;
    }
    if !row.text.chars().any(char::is_control)
        && row.syntax.iter().all(|span| {
            let context_start = row
                .text
                .floor_char_boundary(span.byte_end.saturating_sub(SYNTAX_BOUNDARY_CONTEXT_BYTES));
            matches!(
                GraphemeCursor::new(span.byte_end, row.text.len(), true)
                    .is_boundary(&row.text[context_start..], context_start),
                Ok(true)
            )
        })
    {
        return;
    }
    let mut text = String::with_capacity(row.text.len());
    let mut syntax = Vec::<ViewerCodeSpan>::new();
    let mut spans = row.syntax.iter().peekable();
    let mut column = 0;
    for (start, grapheme) in row.text.grapheme_indices(true) {
        while spans.peek().is_some_and(|span| span.byte_end <= start) {
            spans.next();
        }
        let class = spans.peek().and_then(|span| span.syntax_class);
        let byte_start = text.len();
        append_grapheme(&mut text, &mut column, grapheme);
        if let Some(last) = syntax.last_mut().filter(|last| last.syntax_class == class) {
            last.byte_end = text.len();
        } else {
            syntax.push(ViewerCodeSpan {
                byte_start,
                byte_end: text.len(),
                syntax_class: class,
                changed: false,
            });
        }
    }
    row.text = text;
    row.syntax = syntax;
}

#[cfg(test)]
mod tests {
    use gtl_wire::terminal_diff::{RowKind, TerminalCommits};

    use super::*;

    #[test]
    fn terminal_controls_are_visible_text_and_tabs_keep_columns() {
        assert_eq!(printable("界\tx\u{1b}[2J\r\0"), "界  x\\u{1b}[2J\\r\\u{0}");
        assert_eq!(printable("café\u{85}"), "café\\u{85}");
    }

    #[test]
    fn construction_escapes_controls_in_titles_notes_and_paths() {
        let file = File {
            status: gtl_wire::viewer::ViewerFileStatus::Modified,
            path: "src/\u{1b}[2J.rs".into(),
            added: 2,
            removed: 1,
            compact: Vec::new(),
            full: Vec::new(),
        };
        let diff = TerminalDiff::try_new(
            "head\r".into(),
            vec!["note\0".into()],
            None,
            TerminalCommits::default(),
            vec![file],
        );
        let document = Document::from(diff.unwrap());
        assert_eq!(document.title(), "head\\r");
        assert_eq!(document.notes(), ["note\\u{0}"]);
        assert_eq!(document.file(FileIndex::new(0)).path, "src/\\u{1b}[2J.rs");
        assert_eq!((document.added(), document.removed()), (2, 1));
    }

    #[test]
    fn printable_unicode_keeps_graphemes_in_a_single_syntax_span() {
        use gtl_wire::viewer::ViewerSyntaxClass;

        for (grapheme, split) in [("e\u{301}", 1), ("👩‍💻", 4), ("🇧🇷", 4), ("क्\u{200d}ष", 3)]
        {
            let text = format!("{grapheme} tail");
            let mut row = Row {
                kind: RowKind::Context,
                text: text.clone(),
                old_line_number: Some(1),
                new_line_number: Some(1),
                syntax: vec![
                    ViewerCodeSpan {
                        byte_start: 0,
                        byte_end: split,
                        syntax_class: Some(ViewerSyntaxClass::Keyword),
                        changed: false,
                    },
                    ViewerCodeSpan {
                        byte_start: split,
                        byte_end: text.len(),
                        syntax_class: None,
                        changed: false,
                    },
                ],
            };
            sanitize_row(&mut row);
            assert_eq!(row.text, text);
            assert_eq!(row.syntax.len(), 2);
            assert_eq!(row.syntax[0].text(&row.text), Some(grapheme));
            assert_eq!(row.syntax[0].syntax_class, Some(ViewerSyntaxClass::Keyword));
            assert_eq!(row.syntax[1].text(&row.text), Some(" tail"));
            let sanitized = row.clone();
            sanitize_row(&mut row);
            assert_eq!(row, sanitized);
        }
    }

    #[test]
    fn long_regional_indicator_runs_preserve_every_grapheme_and_style() {
        use gtl_wire::viewer::ViewerSyntaxClass;

        let text = "🇧🇷".repeat(128);
        let mut row = Row {
            kind: RowKind::Context,
            text,
            old_line_number: Some(1),
            new_line_number: Some(1),
            syntax: (0..128)
                .map(|index| ViewerCodeSpan {
                    byte_start: index * 8,
                    byte_end: (index + 1) * 8,
                    syntax_class: (index % 2 == 0).then_some(ViewerSyntaxClass::Keyword),
                    changed: false,
                })
                .collect(),
        };
        let expected = row.clone();
        sanitize_row(&mut row);
        assert_eq!(row, expected);
    }

    #[test]
    fn syntax_offsets_follow_tab_expansion_unicode_and_escaped_controls() {
        use gtl_wire::viewer::ViewerSyntaxClass;
        let text = "\tlet café = \"界e\u{301}\";\u{1b}";
        let string_start = text.find('"').unwrap();
        let string_end = text.rfind('"').unwrap() + 1;
        let mut row = Row {
            kind: RowKind::Added,
            text: text.into(),
            old_line_number: None,
            new_line_number: Some(1),
            syntax: [
                (0, 1, None),
                (1, 4, Some(ViewerSyntaxClass::Keyword)),
                (4, string_start, None),
                (string_start, string_end, Some(ViewerSyntaxClass::String)),
                (string_end, text.len(), None),
            ]
            .into_iter()
            .map(|(byte_start, byte_end, syntax_class)| ViewerCodeSpan {
                byte_start,
                byte_end,
                syntax_class,
                changed: false,
            })
            .collect(),
        };
        sanitize_row(&mut row);
        assert_eq!(row.text, "    let café = \"界e\u{301}\";\\u{1b}");
        assert!(row.syntax.iter().all(|span| span.text(&row.text).is_some()));
        assert_eq!(
            row.syntax
                .iter()
                .find(|span| span.syntax_class == Some(ViewerSyntaxClass::Keyword))
                .unwrap()
                .text(&row.text),
            Some("let")
        );
        assert_eq!(
            row.syntax
                .iter()
                .find(|span| span.syntax_class == Some(ViewerSyntaxClass::String))
                .unwrap()
                .text(&row.text),
            Some("\"界e\u{301}\"")
        );
    }
}
