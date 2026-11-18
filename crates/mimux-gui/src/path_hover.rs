//! Which path the shown terminal marks while Ctrl is held: the pointer's cell picks a path-shaped
//! token locally, the session's machine confirms it, and only a confirmed token still under the
//! pointer opens on Ctrl+click. Pointing elsewhere, or releasing Ctrl, retires a pending
//! confirmation.

use std::ops::Range;

use mimux_models::terminal::{TerminalCell, TerminalRowCells};
use mimux_terminal_engine::{CellWidth, RenderFrame};

use crate::session_files::ResolvedTerminalPath;

/// A cell of the shown terminal and its row, as path resolution reads them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PointedCell {
    pub cell: TerminalCell,
    pub row_cells: TerminalRowCells,
}

impl PointedCell {
    /// `cell` in `frame`, with blank cells as spaces and the second column of a wide character
    /// as an empty string; `None` past the frame's grid or on a row resolution would refuse.
    #[must_use]
    pub fn from_frame(frame: &RenderFrame, cell: TerminalCell) -> Option<Self> {
        let row = frame.rows().get(usize::from(cell.row))?;
        if usize::from(cell.column) >= row.cells().len() {
            return None;
        }
        let cells = row
            .cells()
            .iter()
            .map(
                |frame_cell| match (frame_cell.width(), row.cell_text(frame_cell)) {
                    (CellWidth::SpacerTail, _) => String::new(),
                    (CellWidth::SpacerHead, _) | (_, "") => " ".to_owned(),
                    (_, text) => text.to_owned(),
                },
            )
            .collect();
        Some(Self {
            cell,
            row_cells: TerminalRowCells::try_new(cells).ok()?,
        })
    }

    fn token(&self) -> Option<PointedToken> {
        let token = self.row_cells.path_token_at(self.cell.column)?;
        Some(PointedToken {
            row: self.cell.row,
            columns: token.columns(),
            text: token.as_str().to_owned(),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PointedToken {
    row: u16,
    columns: Range<u16>,
    text: String,
}

/// Identifies one confirmation request, so a late answer for a token the pointer left changes
/// nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathQueryId(u64);

/// A token to confirm with the session's machine.
#[derive(Debug)]
pub struct PathQuery {
    pub id: PathQueryId,
    pub cell: TerminalCell,
    pub row_cells: TerminalRowCells,
}

#[derive(Debug)]
pub enum HoverChange {
    Unchanged,
    /// Unmark the marked path.
    Hide,
    /// Unmark the marked path and confirm another token.
    Resolve(PathQuery),
}

/// What a click with Ctrl held on a marked path asks for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathClick {
    /// Ctrl+click: the path in the file viewer.
    Open,
    /// Ctrl+right-click: the folder holding the path, or the folder it names.
    OpenFolder,
}

/// A confirmed path and the row it shows on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarkedPath {
    pub row: u16,
    pub path: ResolvedTerminalPath,
}

#[derive(Debug, Default)]
pub struct PathHover {
    query_count: u64,
    hovered: Option<Hovered>,
}

#[derive(Debug)]
struct Hovered {
    token: PointedToken,
    resolution: Resolution,
}

#[derive(Debug)]
enum Resolution {
    Pending(PathQueryId),
    Resolved(Option<MarkedPath>),
}

impl PathHover {
    /// Follows the cell under the pointer while Ctrl is held, or `None` otherwise. Moving within
    /// one token keeps its confirmation; each token is confirmed once while the pointer stays.
    pub fn point(&mut self, pointed: Option<PointedCell>) -> HoverChange {
        let Some((pointed, token)) =
            pointed.and_then(|pointed| pointed.token().map(|token| (pointed, token)))
        else {
            return if self.hovered.take().is_some() {
                HoverChange::Hide
            } else {
                HoverChange::Unchanged
            };
        };
        if self
            .hovered
            .as_ref()
            .is_some_and(|hovered| hovered.token == token)
        {
            return HoverChange::Unchanged;
        }
        self.query_count = self.query_count.wrapping_add(1);
        let id = PathQueryId(self.query_count);
        self.hovered = Some(Hovered {
            token,
            resolution: Resolution::Pending(id),
        });
        HoverChange::Resolve(PathQuery {
            id,
            cell: pointed.cell,
            row_cells: pointed.row_cells,
        })
    }

    /// Whether `query` still waits for its answer.
    #[must_use]
    pub fn is_pending(&self, query: PathQueryId) -> bool {
        self.hovered.as_ref().is_some_and(
            |hovered| matches!(hovered.resolution, Resolution::Pending(id) if id == query),
        )
    }

    /// Takes the machine's answer to `query`; returns the path to mark, if any.
    pub fn resolved(
        &mut self,
        query: PathQueryId,
        path: Option<ResolvedTerminalPath>,
    ) -> Option<&MarkedPath> {
        if !self.is_pending(query) {
            return None;
        }
        let hovered = self.hovered.as_mut()?;
        let marked = path.map(|path| MarkedPath {
            row: hovered.token.row,
            path,
        });
        hovered.resolution = Resolution::Resolved(marked);
        match &hovered.resolution {
            Resolution::Resolved(marked) => marked.as_ref(),
            Resolution::Pending(_) => None,
        }
    }

    /// The marked path a Ctrl+click on `pointed` opens: only one confirmed for the same token
    /// in the same place, so output that replaced it opens nothing.
    #[must_use]
    pub fn clicked(&self, pointed: &PointedCell) -> Option<&MarkedPath> {
        let hovered = self.hovered.as_ref()?;
        if pointed.token().as_ref() != Some(&hovered.token) {
            return None;
        }
        match &hovered.resolution {
            Resolution::Resolved(marked) => marked.as_ref(),
            Resolution::Pending(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{files::AbsoluteFilePath, terminal::TerminalPathKind};

    use super::*;

    fn pointed(text: &str, column: u16) -> PointedCell {
        PointedCell {
            cell: TerminalCell { column, row: 2 },
            row_cells: TerminalRowCells::try_new(text.chars().map(String::from).collect()).unwrap(),
        }
    }

    fn resolved(path: &str, columns: Range<u16>) -> ResolvedTerminalPath {
        ResolvedTerminalPath {
            path: AbsoluteFilePath::try_new(path.to_owned()).unwrap(),
            kind: TerminalPathKind::File,
            columns,
        }
    }

    fn query(change: HoverChange) -> PathQuery {
        match change {
            HoverChange::Resolve(query) => Some(query),
            HoverChange::Unchanged | HoverChange::Hide => None,
        }
        .unwrap()
    }

    #[test]
    fn a_token_is_confirmed_once_and_opens_only_where_it_was_confirmed() {
        let mut hover = PathHover::default();
        let line = "see docs/a.md now";
        let first = query(hover.point(Some(pointed(line, 5))));
        assert_eq!(first.cell, TerminalCell { column: 5, row: 2 });
        assert!(matches!(
            hover.point(Some(pointed(line, 9))),
            HoverChange::Unchanged
        ));
        assert!(hover.clicked(&pointed(line, 6)).is_none());
        let marked = hover
            .resolved(first.id, Some(resolved("/srv/docs/a.md", 4..13)))
            .cloned()
            .unwrap();
        assert_eq!(marked.row, 2);
        assert_eq!(hover.clicked(&pointed(line, 12)), Some(&marked));
        assert!(hover.clicked(&pointed(line, 15)).is_none());
        assert!(hover.clicked(&pointed("see docs/b.md now", 6)).is_none());
    }

    #[test]
    fn leaving_a_token_retires_its_query_and_unmarks_it() {
        let mut hover = PathHover::default();
        let line = "a.md b.md";
        let first = query(hover.point(Some(pointed(line, 0))));
        let second = query(hover.point(Some(pointed(line, 6))));
        assert!(!hover.is_pending(first.id));
        assert!(
            hover
                .resolved(first.id, Some(resolved("/a.md", 0..4)))
                .is_none()
        );
        assert!(
            hover
                .resolved(second.id, Some(resolved("/b.md", 5..9)))
                .is_some()
        );
        assert!(matches!(
            hover.point(Some(pointed(line, 4))),
            HoverChange::Hide
        ));
        assert!(matches!(hover.point(None), HoverChange::Unchanged));
        let again = query(hover.point(Some(pointed(line, 6))));
        assert!(matches!(hover.point(None), HoverChange::Hide));
        assert!(!hover.is_pending(again.id));
    }

    #[test]
    fn a_token_the_machine_refuses_stays_unmarked_without_asking_again() {
        let mut hover = PathHover::default();
        let refused = query(hover.point(Some(pointed("nothing.here", 2))));
        assert!(hover.resolved(refused.id, None).is_none());
        assert!(matches!(
            hover.point(Some(pointed("nothing.here", 8))),
            HoverChange::Unchanged
        ));
        assert!(hover.clicked(&pointed("nothing.here", 8)).is_none());
    }
}
