//! Paths under a touch in the terminal, which the session's machine confirms before they open.

use std::ops::Range;

use mimux_models::terminal::{TerminalPathKind, TerminalRowCells};
use mimux_wire::pb;

use super::terminal_selection::TerminalSelectionRange;

/// A row of the session's live screen, counted from zero as its tmux client draws it, with the
/// text of each cell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalScreenRow {
    pub row: u16,
    pub cells: TerminalRowCells,
}

/// The text a resolution request expects for one cell: an empty string for the second column of
/// a wide character, which xterm reports with width zero, and a space for a blank cell.
pub(in crate::views::terminal) fn row_cell_text(width: u32, characters: String) -> String {
    match (width, characters.is_empty()) {
        (0, _) => String::new(),
        (_, true) => " ".to_owned(),
        (_, false) => characters,
    }
}

/// A file or folder the session's machine confirmed under a cell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct ResolvedTerminalPath {
    /// An absolute path on the session's machine, which runs tmux and so roots paths at `/`.
    pub path: String,
    pub kind: TerminalPathKind,
    /// The path's columns in its row, ending before the first column after it.
    pub columns: Range<u16>,
}

impl ResolvedTerminalPath {
    pub(in crate::views::terminal) fn from_response(path: pb::TerminalPath) -> Option<Self> {
        let kind = match pb::TerminalPathKind::try_from(path.kind).ok()? {
            pb::TerminalPathKind::File => TerminalPathKind::File,
            pb::TerminalPathKind::Directory => TerminalPathKind::Directory,
            pb::TerminalPathKind::Unspecified => return None,
        };
        let columns =
            u16::try_from(path.column_start).ok()?..u16::try_from(path.column_end).ok()?;
        // `Path::is_absolute` needs a Unix target, which WebAssembly is not.
        if columns.is_empty() || !path.path.starts_with('/') {
            return None;
        }
        Some(Self {
            path: path.path,
            kind,
            columns,
        })
    }
}

impl ResolvedTerminalPath {
    /// The cells the path covers in `buffer_row`, the row it was resolved from.
    pub(in crate::views::terminal) fn cells(
        &self,
        buffer_row: u32,
    ) -> Option<TerminalSelectionRange> {
        TerminalSelectionRange::within_row(
            buffer_row,
            u32::from(self.columns.start),
            u32::from(self.columns.end).checked_sub(1)?,
        )
    }
}

/// An entry of a folder a session shows: a subfolder, or a file its quick-read policy allows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalFolderEntry {
    pub name: String,
    pub kind: TerminalPathKind,
    pub size_bytes: Option<u64>,
}

impl TerminalFolderEntry {
    /// Folders, linked or not, descend and files open; other entries have no action.
    pub(in crate::views::terminal) fn from_entry(entry: pb::FileEntry) -> Option<Self> {
        let kind = match pb::FileEntryKind::try_from(entry.kind).ok()? {
            pb::FileEntryKind::Directory | pb::FileEntryKind::SymlinkDirectory => {
                TerminalPathKind::Directory
            }
            pb::FileEntryKind::File | pb::FileEntryKind::SymlinkFile => TerminalPathKind::File,
            pb::FileEntryKind::Other | pb::FileEntryKind::Unspecified => return None,
        };
        Some(Self {
            name: entry.name,
            kind,
            size_bytes: entry.size_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_send_wide_characters_once_and_blanks_as_spaces() {
        assert_eq!(row_cell_text(1, "a".to_owned()), "a");
        assert_eq!(row_cell_text(2, "界".to_owned()), "界");
        assert_eq!(row_cell_text(0, String::new()), "");
        assert_eq!(row_cell_text(1, String::new()), " ");
    }

    #[test]
    fn folders_list_subfolders_and_files_and_drop_other_entries() {
        let entry = |kind: pb::FileEntryKind| pb::FileEntry {
            name: "a".to_owned(),
            kind: kind.into(),
            size_bytes: Some(3),
            ..Default::default()
        };
        let kind = |kind| TerminalFolderEntry::from_entry(entry(kind)).map(|entry| entry.kind);
        assert_eq!(
            kind(pb::FileEntryKind::SymlinkDirectory),
            Some(TerminalPathKind::Directory)
        );
        assert_eq!(
            kind(pb::FileEntryKind::SymlinkFile),
            Some(TerminalPathKind::File)
        );
        assert_eq!(kind(pb::FileEntryKind::Other), None);
        assert_eq!(kind(pb::FileEntryKind::Unspecified), None);
    }

    #[test]
    fn resolved_paths_need_a_kind_columns_and_an_absolute_path() {
        let path = |path: &str, kind: pb::TerminalPathKind, columns: Range<u32>| pb::TerminalPath {
            path: path.to_owned(),
            kind: kind.into(),
            column_start: columns.start,
            column_end: columns.end,
        };
        assert_eq!(
            ResolvedTerminalPath::from_response(path(
                "/srv/a.md",
                pb::TerminalPathKind::Directory,
                3..7
            )),
            Some(ResolvedTerminalPath {
                path: "/srv/a.md".to_owned(),
                kind: TerminalPathKind::Directory,
                columns: 3..7,
            })
        );
        for invalid in [
            path("/srv/a.md", pb::TerminalPathKind::Unspecified, 3..7),
            path("/srv/a.md", pb::TerminalPathKind::File, 7..7),
            path("srv/a.md", pb::TerminalPathKind::File, 3..7),
            path("/srv/a.md", pb::TerminalPathKind::File, 3..70_000),
        ] {
            assert_eq!(ResolvedTerminalPath::from_response(invalid), None);
        }
    }
}
