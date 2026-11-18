//! Loaded records as list rows: groups and blocker folds, each followed by its members.

/// What one list row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListRowKind {
    /// A task, possibly with blocked tasks folded under it, or a note.
    Record(usize),
    /// A task group; collapsed, it shows its representative record.
    Group { path: String, representative: usize },
}

#[derive(Clone, Debug)]
pub(crate) struct ListRow {
    pub kind: ListRowKind,
    /// Levels below a top-level row.
    pub depth: usize,
    /// Tasks folded inside this row, nested ones included.
    pub folded_count: u64,
    /// One past the index of this row's last member.
    members_end: usize,
}

impl ListRow {
    /// The record this row opens and previews: a group's representative.
    pub fn record(&self) -> usize {
        match &self.kind {
            ListRowKind::Record(record) => *record,
            ListRowKind::Group { representative, .. } => *representative,
        }
    }
}

/// Rows in pre-order: every row is followed by its members, nested to any depth.
#[derive(Clone, Debug, Default)]
pub(crate) struct ListTree {
    rows: Vec<ListRow>,
}

impl ListTree {
    /// One top-level row per record, as in a listing without groups or folds.
    #[cfg(test)]
    pub fn flat(records: usize) -> Self {
        let mut tree = ListTreeBuilder::default();
        for record in 0..records {
            tree.push_record(record);
        }
        tree.finish()
    }

    pub fn rows(&self) -> &[ListRow] {
        &self.rows
    }

    pub fn row(&self, index: usize) -> &ListRow {
        &self.rows[index]
    }

    /// Whether any row folds members.
    pub fn has_folds(&self) -> bool {
        (0..self.rows.len()).any(|index| self.has_members(index))
    }

    pub fn has_members(&self, index: usize) -> bool {
        self.rows[index].members_end > index + 1
    }

    /// Whether `member` is nested, at any depth, inside the row at `index`.
    pub fn contains(&self, index: usize, member: usize) -> bool {
        member > index && member < self.rows[index].members_end
    }

    /// The row this one is nested in.
    pub fn parent(&self, index: usize) -> Option<usize> {
        let depth = self.rows[index].depth.checked_sub(1)?;
        (0..index).rev().find(|&row| self.rows[row].depth == depth)
    }

    /// Rows to list, in order: rows whose records pass `shown` and the rows they are nested in.
    /// Members appear below rows that `expanded` accepts or, when `reveal` is set, below every row
    /// holding a shown record, so that searches expand to their matches.
    pub fn visible(
        &self,
        shown: &[bool],
        reveal: bool,
        expanded: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let count = self.rows.len();
        // Whether a row's members, at any depth, hold a shown record.
        let mut members_shown = vec![false; count];
        let mut subtree_shown = vec![false; count];
        for index in (0..count).rev() {
            let mut member = index + 1;
            while member < self.rows[index].members_end {
                members_shown[index] |= subtree_shown[member];
                member = self.rows[member].members_end;
            }
            let own = match self.rows[index].kind {
                ListRowKind::Record(record) => shown[record],
                ListRowKind::Group { .. } => false,
            };
            subtree_shown[index] = own || members_shown[index];
        }
        let mut visible = Vec::new();
        let mut index = 0;
        while index < count {
            if !subtree_shown[index] {
                index = self.rows[index].members_end;
                continue;
            }
            visible.push(index);
            let open = if reveal {
                members_shown[index]
            } else {
                self.has_members(index) && expanded(index)
            };
            index = if open {
                index + 1
            } else {
                self.rows[index].members_end
            };
        }
        visible
    }
}

/// A row whose members are being added; [`ListTreeBuilder::close`] ends it.
#[must_use]
pub(crate) struct OpenRow(usize);

/// Builds a [`ListTree`] in pre-order; rows close in the reverse order they opened.
#[derive(Default)]
pub(crate) struct ListTreeBuilder {
    rows: Vec<ListRow>,
    open: Vec<usize>,
}

impl ListTreeBuilder {
    pub fn push_record(&mut self, record: usize) {
        let row = self.open_record(record, 0);
        self.close(row);
    }

    pub fn open_record(&mut self, record: usize, folded_count: u64) -> OpenRow {
        self.open(ListRowKind::Record(record), folded_count)
    }

    /// Opens a group whose representative is chosen among its members when it closes.
    pub fn open_group(&mut self, path: String, folded_count: u64) -> OpenRow {
        self.open(
            ListRowKind::Group {
                path,
                representative: usize::MAX,
            },
            folded_count,
        )
    }

    fn open(&mut self, kind: ListRowKind, folded_count: u64) -> OpenRow {
        let index = self.rows.len();
        self.rows.push(ListRow {
            kind,
            depth: self.open.len(),
            folded_count,
            members_end: index + 1,
        });
        self.open.push(index);
        OpenRow(index)
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "consuming the token ends the row"
    )]
    pub fn close(&mut self, row: OpenRow) {
        let OpenRow(index) = row;
        let closed = self.open.pop();
        debug_assert_eq!(closed, Some(index), "list rows must close in reverse order");
        self.rows[index].members_end = self.rows.len();
    }

    pub fn close_group(&mut self, row: OpenRow, representative: usize) {
        if let ListRowKind::Group {
            representative: chosen,
            ..
        } = &mut self.rows[row.0].kind
        {
            *chosen = representative;
        }
        self.close(row);
    }

    /// Record indices of the rows added since `row` opened.
    pub fn records_since(&self, row: &OpenRow) -> impl Iterator<Item = usize> + '_ {
        self.rows[row.0 + 1..]
            .iter()
            .filter_map(|member| match member.kind {
                ListRowKind::Record(record) => Some(record),
                ListRowKind::Group { .. } => None,
            })
    }

    pub fn finish(self) -> ListTree {
        debug_assert!(self.open.is_empty(), "every list row must close");
        ListTree { rows: self.rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `release_prep` holds record 0, which folds record 1; record 2 is a top-level task.
    fn tree() -> ListTree {
        let mut tree = ListTreeBuilder::default();
        let group = tree.open_group("release_prep".into(), 2);
        let blocker = tree.open_record(0, 1);
        tree.push_record(1);
        tree.close(blocker);
        tree.close_group(group, 0);
        tree.push_record(2);
        tree.finish()
    }

    #[test]
    fn collapsed_rows_hide_members_until_expanded_or_revealed_by_a_match() {
        let tree = tree();
        assert_eq!(tree.visible(&[true; 3], false, |_| false), [0, 3]);
        assert_eq!(tree.visible(&[true; 3], false, |row| row == 0), [0, 1, 3]);
        assert_eq!(tree.visible(&[true; 3], false, |_| true), [0, 1, 2, 3]);
        assert_eq!(
            tree.visible(&[false, true, false], true, |_| false),
            [0, 1, 2]
        );
        assert_eq!(tree.visible(&[true, false, false], true, |_| true), [0, 1]);
        assert_eq!(tree.visible(&[false, false, true], true, |_| true), [3]);
    }

    #[test]
    fn rows_know_their_members_parents_and_representatives() {
        let tree = tree();
        assert!(tree.has_members(0) && tree.has_members(1) && !tree.has_members(2));
        assert!(tree.contains(0, 2) && !tree.contains(1, 3) && !tree.contains(2, 2));
        assert_eq!(
            [0, 1, 2, 3].map(|row| tree.parent(row)),
            [None, Some(0), Some(1), None]
        );
        assert_eq!(tree.row(0).record(), 0);
        assert_eq!(tree.row(2).depth, 2);
        assert_eq!(
            ListTree::flat(2).visible(&[true, false], false, |_| false),
            [0]
        );
    }
}
