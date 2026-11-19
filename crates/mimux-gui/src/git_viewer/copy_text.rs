//! The text the git window copies from selected diff rows: each row's full source, which the git
//! module reads a bounded range at a time, in row order, with an optional header naming each
//! file's path and line numbers.

use std::ops::Range;

use gtl_client::{ViewerClient, ViewerClientError};
use gtl_models::failure::{Failure, ViewerFailure};
use gtl_wire::viewer::{
    ReadViewerDiffText, VIEWER_ROW_RANGE_MAX_ROWS, ViewerDiffFileId, ViewerDiffTextLine,
    ViewerRowRange, ViewerViewIdentity,
};

/// Bounds the text one copy gathers.
pub const COPY_BYTES_MAX: usize = 32 * 1024 * 1024;

/// The selected rows of one file, by their index within the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedRows {
    pub file: ViewerDiffFileId,
    pub path: String,
    pub rows: Range<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineSide {
    Older,
    Newer,
}

/// A copied row's source line, from the side the row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiedLine {
    pub side: LineSide,
    pub line_number: u32,
    pub text: String,
}

/// The copied lines of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiedFile {
    pub path: String,
    pub lines: Vec<CopiedLine>,
}

#[derive(Debug, thiserror::Error)]
pub enum CopySelectionError {
    #[error(transparent)]
    Client(#[from] ViewerClientError),
    #[error("The selection is larger than {} MiB; select fewer rows.", COPY_BYTES_MAX / 1024 / 1024)]
    TooLarge,
}

/// Reads the full source of `selected` rows of the view `identity` names, both sides of each
/// row, keeping the newer side's line where a row has both.
///
/// # Errors
///
/// Returns the git module's refusal, or [`CopySelectionError::TooLarge`] once the text passes
/// [`COPY_BYTES_MAX`].
pub async fn read_selection(
    client: &mut ViewerClient,
    identity: ViewerViewIdentity,
    selected: &[SelectedRows],
) -> Result<Vec<CopiedFile>, CopySelectionError> {
    let mut files = Vec::with_capacity(selected.len());
    let mut bytes = 0usize;
    for selection in selected {
        let lines = read_file(client, identity, selection, &mut bytes).await?;
        files.push(CopiedFile {
            path: selection.path.clone(),
            lines,
        });
    }
    Ok(files)
}

/// Reads one file's selected rows, halving a range the git module finds too large to answer,
/// and adds the text's size to `bytes`.
async fn read_file(
    client: &mut ViewerClient,
    identity: ViewerViewIdentity,
    selection: &SelectedRows,
    bytes: &mut usize,
) -> Result<Vec<CopiedLine>, CopySelectionError> {
    let mut lines = Vec::new();
    let mut pending = chunks(selection.rows.clone());
    while let Some(rows) = pending.pop() {
        let read = match read_rows(client, identity, &selection.file, rows.clone()).await {
            Ok(read) => read,
            Err(ViewerClientError::Failed(Failure::Viewer(ViewerFailure::RangeTooLarge)))
                if rows.len() > 1 =>
            {
                let middle = rows.start + (rows.end - rows.start) / 2;
                pending.push(middle..rows.end);
                pending.push(rows.start..middle);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        *bytes = read.iter().fold(*bytes, |total, line| {
            total.saturating_add(line.text.len()).saturating_add(1)
        });
        if *bytes > COPY_BYTES_MAX {
            return Err(CopySelectionError::TooLarge);
        }
        lines.extend(read);
    }
    Ok(lines)
}

/// `rows` split into ranges the git module accepts, the first last so they pop in row order.
fn chunks(rows: Range<u32>) -> Vec<Range<u32>> {
    let step = u32::try_from(VIEWER_ROW_RANGE_MAX_ROWS).unwrap_or(u32::MAX);
    let mut chunks: Vec<Range<u32>> = rows
        .clone()
        .step_by(step as usize)
        .map(|start| start..start.saturating_add(step).min(rows.end))
        .collect();
    chunks.reverse();
    chunks
}

async fn read_rows(
    client: &mut ViewerClient,
    identity: ViewerViewIdentity,
    file: &ViewerDiffFileId,
    rows: Range<u32>,
) -> Result<Vec<CopiedLine>, ViewerClientError> {
    let row_range = ViewerRowRange::try_new(rows.start, rows.end - rows.start)
        .map_err(|_| ViewerClientError::InvalidMessage)?;
    let mut request = ReadViewerDiffText {
        identity,
        file: file.clone(),
        row_range,
        old_side: false,
    };
    let newer = client.read_diff_text(request.clone()).await?;
    request.old_side = true;
    let older = client.read_diff_text(request).await?;
    Ok(merge_sides(newer, older))
}

/// One line per row that has one, in row order: the newer side's where the row has both, as a
/// context row does, else the older side's, as a removed row does.
#[must_use]
pub fn merge_sides(
    newer: Vec<ViewerDiffTextLine>,
    older: Vec<ViewerDiffTextLine>,
) -> Vec<CopiedLine> {
    let mut merged = Vec::with_capacity(newer.len().max(older.len()));
    let mut newer = newer.into_iter().peekable();
    let mut older = older.into_iter().peekable();
    loop {
        let take_newer = match (newer.peek(), older.peek()) {
            (Some(new), Some(old)) => new.row_index <= old.row_index,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        if take_newer {
            let Some(line) = newer.next() else { break };
            if older
                .peek()
                .is_some_and(|old| old.row_index == line.row_index)
            {
                older.next();
            }
            merged.push(copied(LineSide::Newer, line));
        } else if let Some(line) = older.next() {
            merged.push(copied(LineSide::Older, line));
        }
    }
    merged
}

fn copied(side: LineSide, line: ViewerDiffTextLine) -> CopiedLine {
    CopiedLine {
        side,
        line_number: line.line_number,
        text: line.text,
    }
}

/// The clipboard text of `files`: their lines, each ending in a newline. With
/// `with_line_context`, each file's lines follow a header such as `src/main.rs:12-14`, naming the
/// newer side's line numbers, or the older side's with `(removed)` when only removed lines were
/// copied, and a blank line separates files.
#[must_use]
pub fn clipboard_text(files: &[CopiedFile], with_line_context: bool) -> String {
    let mut text = String::new();
    for file in files.iter().filter(|file| !file.lines.is_empty()) {
        if with_line_context {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&line_context(file));
            text.push('\n');
        }
        for line in &file.lines {
            text.push_str(&line.text);
            text.push('\n');
        }
    }
    text
}

fn line_context(file: &CopiedFile) -> String {
    let numbers = |side| {
        file.lines
            .iter()
            .filter(move |line| line.side == side)
            .map(|line| line.line_number)
    };
    let (side, suffix) = if numbers(LineSide::Newer).next().is_some() {
        (LineSide::Newer, "")
    } else {
        (LineSide::Older, " (removed)")
    };
    let first = numbers(side).min().unwrap_or_default();
    let last = numbers(side).max().unwrap_or_default();
    if first == last {
        format!("{}:{first}{suffix}", file.path)
    } else {
        format!("{}:{first}-{last}{suffix}", file.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(row_index: u32, line_number: u32, text: &str) -> ViewerDiffTextLine {
        ViewerDiffTextLine {
            line_number,
            text: text.to_owned(),
            row_index,
        }
    }

    fn texts(lines: &[CopiedLine]) -> Vec<(LineSide, u32, &str)> {
        lines
            .iter()
            .map(|line| (line.side, line.line_number, line.text.as_str()))
            .collect()
    }

    #[test]
    fn merges_unified_sides_in_row_order_with_context_rows_once() {
        // Rows: 0 hunk, 1 context, 2 removed, 3 removed, 4 added, 5 context.
        let newer = vec![line(1, 10, "keep"), line(4, 11, "new"), line(5, 12, "tail")];
        let older = vec![
            line(1, 10, "keep"),
            line(2, 11, "gone"),
            line(3, 12, "gone too"),
            line(5, 13, "tail"),
        ];
        assert_eq!(
            texts(&merge_sides(newer, older)),
            [
                (LineSide::Newer, 10, "keep"),
                (LineSide::Older, 11, "gone"),
                (LineSide::Older, 12, "gone too"),
                (LineSide::Newer, 11, "new"),
                (LineSide::Newer, 12, "tail"),
            ]
        );
    }

    #[test]
    fn merges_split_pairs_to_their_newer_side_and_lone_removals_to_the_older() {
        let newer = vec![line(0, 4, "changed")];
        let older = vec![line(0, 4, "was"), line(1, 5, "dropped")];
        assert_eq!(
            texts(&merge_sides(newer, older)),
            [
                (LineSide::Newer, 4, "changed"),
                (LineSide::Older, 5, "dropped")
            ]
        );
    }

    #[test]
    fn chunks_pop_in_row_order_within_the_range_limit() {
        let max = u32::try_from(VIEWER_ROW_RANGE_MAX_ROWS).unwrap();
        let mut chunks = chunks(3..max * 2 + 10);
        let mut popped = Vec::new();
        while let Some(chunk) = chunks.pop() {
            popped.push(chunk);
        }
        assert_eq!(
            popped,
            [3..max + 3, max + 3..max * 2 + 3, max * 2 + 3..max * 2 + 10]
        );
    }

    fn file(path: &str, lines: &[(LineSide, u32, &str)]) -> CopiedFile {
        CopiedFile {
            path: path.to_owned(),
            lines: lines
                .iter()
                .map(|&(side, line_number, text)| CopiedLine {
                    side,
                    line_number,
                    text: text.to_owned(),
                })
                .collect(),
        }
    }

    #[test]
    fn clipboard_text_names_each_file_and_its_newer_lines_when_asked() {
        let files = [
            file(
                "src/a.rs",
                &[
                    (LineSide::Older, 3, "old"),
                    (LineSide::Newer, 3, "new"),
                    (LineSide::Newer, 4, "next"),
                ],
            ),
            file("src/empty.rs", &[]),
            file("src/b.rs", &[(LineSide::Older, 7, "gone")]),
        ];
        assert_eq!(clipboard_text(&files, false), "old\nnew\nnext\ngone\n");
        assert_eq!(
            clipboard_text(&files, true),
            "src/a.rs:3-4\nold\nnew\nnext\n\nsrc/b.rs:7 (removed)\ngone\n"
        );
    }
}
