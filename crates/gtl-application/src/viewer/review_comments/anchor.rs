use std::ops::RangeInclusive;

use gtl_models::diffs::{ReviewCommentAnchor, ReviewCommentExcerpt, ReviewCommentSide};
use gtl_parser::index::DiffIndex;
use gtl_wire::viewer::{ViewerDiffLayout, review_comments::ViewerRowSpan};

use super::CurrentPlacement;
use crate::diffs::source_lines::DiffSourceLines;

/// Each side's line-to-row table for one file, built when a comment first needs it.
#[derive(Default)]
pub(super) struct SideRows {
    old: Option<SideLineRows>,
    new: Option<SideLineRows>,
}

impl SideRows {
    pub(super) fn get(
        &mut self,
        lines: &DiffSourceLines,
        side: ReviewCommentSide,
    ) -> &SideLineRows {
        let table = match side {
            ReviewCommentSide::Old => &mut self.old,
            ReviewCommentSide::New => &mut self.new,
        };
        table.get_or_insert_with(|| SideLineRows::new(lines.index(), side))
    }
}

/// Unified rows holding one side's numbered lines, ascending by line number.
pub(super) struct SideLineRows(Vec<(u32, usize)>);

impl SideLineRows {
    pub(super) fn new(index: &DiffIndex, side: ReviewCommentSide) -> Self {
        Self(
            index
                .unified_lines()
                .iter()
                .enumerate()
                .filter_map(|(row, line)| {
                    let number = match side {
                        ReviewCommentSide::Old => line.old_line_number,
                        ReviewCommentSide::New => line.new_line_number,
                    }?;
                    Some((number.into_inner(), row))
                })
                .collect(),
        )
    }

    fn row(&self, line: u32) -> Option<usize> {
        self.0
            .binary_search_by_key(&line, |(number, _)| *number)
            .ok()
            .map(|position| self.0[position].1)
    }

    /// The unified rows from the anchor's first line through its last when one hunk holds both.
    pub(super) fn locate(
        &self,
        index: &DiffIndex,
        anchor: ReviewCommentAnchor,
    ) -> Option<RangeInclusive<usize>> {
        let first = self.row(anchor.lines.first().get())?;
        let last = self.row(anchor.lines.last().get())?;
        let hunk = index.hunk_ordinal(first)?;
        (index.hunk_ordinal(last) == Some(hunk)).then_some(first..=last)
    }

    /// Places a thread beneath the last shown anchored line, or beneath the last shown line
    /// before the anchor when the shown density omits every anchored line.
    pub(super) fn place(&self, anchor: ReviewCommentAnchor) -> UnifiedPlacement {
        let through_last = self
            .0
            .partition_point(|(number, _)| *number <= anchor.lines.last().get());
        let from_first = self
            .0
            .partition_point(|(number, _)| *number < anchor.lines.first().get());
        let thread_row = through_last
            .checked_sub(1)
            .map_or(0, |position| self.0[position].1);
        UnifiedPlacement {
            thread_row,
            covered: (from_first < through_last)
                .then(|| self.0[from_first].1..=self.0[through_last - 1].1),
        }
    }
}

pub(super) struct UnifiedPlacement {
    thread_row: usize,
    covered: Option<RangeInclusive<usize>>,
}

impl UnifiedPlacement {
    /// Orders comments by where their thread appears, then by where their lines start.
    pub(super) fn order_key(&self) -> (usize, usize) {
        (
            self.thread_row,
            self.covered
                .as_ref()
                .map_or(self.thread_row, |covered| *covered.start()),
        )
    }

    pub(super) fn in_layout(
        &self,
        lines: &DiffSourceLines,
        layout: ViewerDiffLayout,
    ) -> CurrentPlacement {
        let row = |unified_row: usize| {
            let row = match layout {
                ViewerDiffLayout::Unified => Some(unified_row),
                ViewerDiffLayout::Split => lines.index().split_row(unified_row),
            };
            row.map_or(0, |row| u32::try_from(row).unwrap_or(u32::MAX))
        };
        CurrentPlacement {
            thread_row: row(self.thread_row),
            covered_rows: self.covered.as_ref().and_then(|covered| {
                ViewerRowSpan::try_new(row(*covered.start()), row(*covered.end())).ok()
            }),
        }
    }
}

pub(super) fn excerpt(
    lines: &DiffSourceLines,
    rows: RangeInclusive<usize>,
) -> ReviewCommentExcerpt {
    let unified = lines.index().unified_lines();
    ReviewCommentExcerpt::from_rows(
        unified
            .get(rows)
            .unwrap_or_default()
            .iter()
            .map(|line| lines.line(line.source_index)),
    )
}

#[cfg(test)]
mod tests {
    use gtl_models::diffs::ReviewCommentLines;

    use super::*;

    fn lines() -> DiffSourceLines {
        [
            "--- a/lexer.rs",
            "+++ b/lexer.rs",
            "@@ -36,6 +36,7 @@ impl Lexer",
            " fn next_token() {",
            "     skip();",
            "-    let token = scan()?;",
            "+    let start = position;",
            "+    let token = scan().at(start)?;",
            "     token",
            " }",
            "@@ -80,2 +81,2 @@",
            "-    old_tail();",
            "+    new_tail();",
            " }",
        ]
        .into_iter()
        .collect()
    }

    fn anchor(side: ReviewCommentSide, first: u32, last: u32) -> ReviewCommentAnchor {
        ReviewCommentAnchor {
            side,
            lines: ReviewCommentLines::try_new(first, last).unwrap(),
        }
    }

    #[test]
    fn anchors_resolve_inside_one_hunk_and_keep_interleaved_rows() {
        let lines = lines();
        let rows = |side| SideLineRows::new(lines.index(), side);
        let new = rows(ReviewCommentSide::New);
        let range = new
            .locate(lines.index(), anchor(ReviewCommentSide::New, 37, 39))
            .unwrap();
        assert_eq!(
            excerpt(&lines, range).rows(),
            [
                "     skip();",
                "-    let token = scan()?;",
                "+    let start = position;",
                "+    let token = scan().at(start)?;",
            ]
        );
        assert_eq!(
            new.locate(lines.index(), anchor(ReviewCommentSide::New, 41, 81)),
            None,
            "the run crosses two hunks"
        );
        assert_eq!(
            new.locate(lines.index(), anchor(ReviewCommentSide::New, 50, 50)),
            None,
            "the line is outside every hunk"
        );
        let old = rows(ReviewCommentSide::Old);
        assert_eq!(
            old.locate(lines.index(), anchor(ReviewCommentSide::Old, 38, 38)),
            Some(5..=5)
        );
    }

    #[test]
    fn threads_follow_the_last_shown_line_in_either_layout() {
        let lines = lines();
        let old = SideLineRows::new(lines.index(), ReviewCommentSide::Old);
        let removed = old.place(anchor(ReviewCommentSide::Old, 38, 38));
        assert_eq!(
            removed.in_layout(&lines, ViewerDiffLayout::Unified),
            CurrentPlacement {
                thread_row: 5,
                covered_rows: ViewerRowSpan::try_new(5, 5).ok(),
            }
        );
        assert_eq!(
            removed.in_layout(&lines, ViewerDiffLayout::Split),
            CurrentPlacement {
                thread_row: 5,
                covered_rows: ViewerRowSpan::try_new(5, 5).ok(),
            }
        );
        let new = SideLineRows::new(lines.index(), ReviewCommentSide::New);
        let paired = new.place(anchor(ReviewCommentSide::New, 38, 38));
        assert_eq!(
            paired.in_layout(&lines, ViewerDiffLayout::Split),
            CurrentPlacement {
                thread_row: 5,
                covered_rows: ViewerRowSpan::try_new(5, 5).ok(),
            },
            "the added line shares the removed line's split row"
        );
        let omitted = new.place(anchor(ReviewCommentSide::New, 60, 70));
        assert_eq!(
            omitted.in_layout(&lines, ViewerDiffLayout::Unified),
            CurrentPlacement {
                thread_row: 9,
                covered_rows: None,
            }
        );
    }
}
