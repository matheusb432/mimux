use std::path::PathBuf;

pub mod overview;

use crate::{
    terminal_diff::{
        self, ReadTerminalDiff, SnapshotError, TerminalChanges, TerminalCheckout, TerminalCommits,
    },
    v1,
    viewer::{ViewerCodeLine, ViewerCommitSummary},
};

#[must_use]
pub fn encode_checkout(checkout: &TerminalCheckout) -> v1::TerminalCheckout {
    v1::TerminalCheckout {
        repository: checkout.repository.to_string(),
        branch: checkout.branch.to_string(),
    }
}

pub fn decode_checkout(checkout: v1::TerminalCheckout) -> Result<TerminalCheckout, SnapshotError> {
    Ok(TerminalCheckout {
        repository: PathBuf::from(checkout.repository)
            .try_into()
            .map_err(|_| SnapshotError::Invalid)?,
        branch: checkout
            .branch
            .try_into()
            .map_err(|_| SnapshotError::Invalid)?,
    })
}

#[must_use]
pub fn encode_changes(changes: &TerminalChanges) -> Option<v1::TerminalChanges> {
    use v1::terminal_changes::Shown;
    let shown = match changes {
        TerminalChanges::Comparison => return None,
        TerminalChanges::Commit(id) => Shown::Commit(id.to_string()),
        TerminalChanges::Uncommitted => Shown::Uncommitted(v1::Empty {}),
    };
    Some(v1::TerminalChanges { shown: Some(shown) })
}

pub fn decode_changes(
    changes: Option<v1::TerminalChanges>,
) -> Result<TerminalChanges, SnapshotError> {
    use v1::terminal_changes::Shown;
    let Some(changes) = changes else {
        return Ok(TerminalChanges::Comparison);
    };
    match changes.shown.ok_or(SnapshotError::Invalid)? {
        Shown::Commit(id) => Ok(TerminalChanges::Commit(
            id.parse().map_err(|_| SnapshotError::Invalid)?,
        )),
        Shown::Uncommitted(_) => Ok(TerminalChanges::Uncommitted),
    }
}

#[must_use]
pub fn encode_read_terminal_diff(request: &ReadTerminalDiff) -> v1::ReadTerminalDiffRequest {
    match request {
        ReadTerminalDiff::Repository {
            working_directory,
            target,
            changes,
        } => v1::ReadTerminalDiffRequest {
            working_directory: working_directory.to_string_lossy().into_owned(),
            target: Some(super::diff_target::encode_diff_target(target)),
            text: None,
            changes: encode_changes(changes),
        },
        ReadTerminalDiff::Text { text_id, label } => v1::ReadTerminalDiffRequest {
            working_directory: String::new(),
            target: None,
            text: Some(v1::TerminalTextDiff {
                text_id: text_id.to_string(),
                label: label.clone(),
            }),
            changes: None,
        },
    }
}

#[must_use]
pub fn encode_commit(commit: &ViewerCommitSummary) -> v1::ViewerCommitSummary {
    v1::ViewerCommitSummary {
        id: commit.id.to_string(),
        subject: commit.subject.clone(),
        body: commit.body.clone(),
        committed_at: commit.committed_at.to_string(),
        is_merge: commit.is_merge,
        body_omitted: false,
    }
}

pub fn encode_row(row: &terminal_diff::Row) -> Result<v1::TerminalDiffRow, SnapshotError> {
    let syntax = if row.syntax.is_empty() {
        Vec::new()
    } else {
        super::viewer::encode_viewer_code_line(ViewerCodeLine {
            text: row.text.clone(),
            spans: row.syntax.clone(),
            omitted_character_count: None,
        })
        .map_err(|_| SnapshotError::Invalid)?
        .spans
    };
    Ok(v1::TerminalDiffRow {
        kind: match row.kind {
            terminal_diff::RowKind::Meta => v1::TerminalDiffRowKind::Meta,
            terminal_diff::RowKind::Hunk => v1::TerminalDiffRowKind::Hunk,
            terminal_diff::RowKind::Context => v1::TerminalDiffRowKind::Context,
            terminal_diff::RowKind::Added => v1::TerminalDiffRowKind::Added,
            terminal_diff::RowKind::Removed => v1::TerminalDiffRowKind::Removed,
        } as i32,
        text: row.text.clone(),
        old_line_number: row.old_line_number,
        new_line_number: row.new_line_number,
        syntax,
    })
}

pub fn decode_row(row: v1::TerminalDiffRow) -> Result<terminal_diff::Row, SnapshotError> {
    if row.syntax.len() > terminal_diff::ROW_SYNTAX_SPANS_MAX {
        return Err(SnapshotError::TooLarge);
    }
    let kind = match v1::TerminalDiffRowKind::try_from(row.kind) {
        Ok(v1::TerminalDiffRowKind::Meta) => terminal_diff::RowKind::Meta,
        Ok(v1::TerminalDiffRowKind::Hunk) => terminal_diff::RowKind::Hunk,
        Ok(v1::TerminalDiffRowKind::Context) => terminal_diff::RowKind::Context,
        Ok(v1::TerminalDiffRowKind::Added) => terminal_diff::RowKind::Added,
        Ok(v1::TerminalDiffRowKind::Removed) => terminal_diff::RowKind::Removed,
        _ => return Err(SnapshotError::Invalid),
    };
    let has_syntax = !row.syntax.is_empty();
    let code = super::viewer::decode_viewer_code_line(v1::ViewerCodeLine {
        text: row.text,
        spans: row.syntax,
        omitted_character_count: None,
    })
    .map_err(|_| SnapshotError::Invalid)?;
    Ok(terminal_diff::Row {
        kind,
        text: code.text,
        old_line_number: row.old_line_number,
        new_line_number: row.new_line_number,
        syntax: code
            .spans
            .into_iter()
            .filter(|span| has_syntax && span.byte_start < span.byte_end)
            .collect(),
    })
}

pub(super) fn decode_commit(
    commit: v1::ViewerCommitSummary,
) -> Result<ViewerCommitSummary, SnapshotError> {
    if commit.body_omitted {
        return Err(SnapshotError::Invalid);
    }
    super::viewer::decode_viewer_commit_summary(commit).map_err(|_| SnapshotError::Invalid)
}

#[derive(Default)]
pub struct SnapshotDecoder {
    header: Option<(v1::TerminalDiffHeader, Option<TerminalCheckout>)>,
    commits: Vec<ViewerCommitSummary>,
    files: Vec<terminal_diff::File>,
    budget: terminal_diff::SnapshotBudget,
    completed: bool,
}

impl SnapshotDecoder {
    pub fn accept(&mut self, response: v1::ReadTerminalDiffResponse) -> Result<(), SnapshotError> {
        use v1::read_terminal_diff_response::Event;
        if self.completed {
            return Err(SnapshotError::Invalid);
        }
        match response.event.ok_or(SnapshotError::Invalid)? {
            Event::Header(mut header) if self.header.is_none() => {
                self.budget.add_header(&header.title, &header.notes)?;
                let checkout = header.checkout.take().map(decode_checkout).transpose()?;
                self.budget.add_checkout(checkout.as_ref())?;
                self.header = Some((header, checkout));
            }
            Event::Commits(batch) if self.header.is_some() && self.files.is_empty() => {
                if batch.commits.is_empty()
                    || batch.commits.len() > terminal_diff::BATCH_COMMITS_MAX
                {
                    return Err(SnapshotError::Invalid);
                }
                for raw in batch.commits {
                    let commit = decode_commit(raw)?;
                    self.budget.add_commit(&commit)?;
                    self.commits.push(commit);
                }
            }
            Event::File(file) if self.header.is_some() => {
                self.budget.add_file(&file.path)?;
                self.files.push(terminal_diff::File {
                    path: file.path,
                    status: super::viewer::decode_file_status(file.status)
                        .map_err(|_| SnapshotError::Invalid)?,
                    added: file.added,
                    removed: file.removed,
                    compact: Vec::new(),
                    full: Vec::new(),
                });
            }
            Event::Rows(batch) if self.header.is_some() => {
                if batch.rows.is_empty() || batch.rows.len() > terminal_diff::BATCH_ROWS_MAX {
                    return Err(SnapshotError::Invalid);
                }
                let file = self.files.last_mut().ok_or(SnapshotError::Invalid)?;
                if !batch.full_context && !file.full.is_empty() {
                    return Err(SnapshotError::Invalid);
                }
                let target = if batch.full_context {
                    &mut file.full
                } else {
                    &mut file.compact
                };
                for raw in batch.rows {
                    let row = decode_row(raw)?;
                    self.budget.add_row(&row)?;
                    target.push(row);
                }
            }
            Event::Completed(_) if self.header.is_some() => self.completed = true,
            _ => return Err(SnapshotError::Invalid),
        }
        Ok(())
    }

    pub fn finish(self) -> Result<terminal_diff::TerminalDiff, SnapshotError> {
        if !self.completed {
            return Err(SnapshotError::Invalid);
        }
        let (header, checkout) = self.header.ok_or(SnapshotError::Invalid)?;
        terminal_diff::TerminalDiff::try_new(
            header.title,
            header.notes,
            checkout,
            TerminalCommits::try_new(self.commits, decode_changes(header.changes)?)?,
            self.files,
        )
    }
}

pub fn encode_copy_selection(
    selection: &terminal_diff::pages::CopySelection,
) -> Result<v1::TerminalCopySelection, SnapshotError> {
    let index = |value| u32::try_from(value).map_err(|_| SnapshotError::Invalid);
    Ok(v1::TerminalCopySelection {
        files: selection
            .files()
            .iter()
            .copied()
            .map(index)
            .collect::<Result<_, _>>()?,
        start_row: selection.start().row.map(index).transpose()?,
        start_byte: index(selection.start().byte)?,
        end_row: selection.end().row.map(index).transpose()?,
        end_byte: index(selection.end().byte)?,
    })
}

pub fn decode_copy_selection(
    selection: v1::TerminalCopySelection,
) -> Result<terminal_diff::pages::CopySelection, SnapshotError> {
    terminal_diff::pages::CopySelection::try_new(
        selection
            .files
            .into_iter()
            .map(|file| file as usize)
            .collect(),
        terminal_diff::pages::TextPosition {
            row: selection.start_row.map(|row| row as usize),
            byte: selection.start_byte as usize,
        },
        terminal_diff::pages::TextPosition {
            row: selection.end_row.map(|row| row as usize),
            byte: selection.end_byte as usize,
        },
    )
}

#[cfg(test)]
mod tests {
    use v1::read_terminal_diff_response::Event;

    use super::*;

    fn accept(decoder: &mut SnapshotDecoder, event: Event) -> Result<(), SnapshotError> {
        decoder.accept(v1::ReadTerminalDiffResponse { event: Some(event) })
    }
    fn started() -> SnapshotDecoder {
        let mut decoder = SnapshotDecoder::default();
        accept(
            &mut decoder,
            Event::Header(v1::TerminalDiffHeader {
                title: "Review".into(),
                ..Default::default()
            }),
        )
        .unwrap();
        accept(
            &mut decoder,
            Event::File(v1::TerminalDiffFile {
                path: "a.rs".into(),
                status: v1::ViewerFileStatus::Added as i32,
                added: 1,
                removed: 0,
            }),
        )
        .unwrap();
        decoder
    }
    fn rows(kind: i32, text: String, full_context: bool) -> Event {
        Event::Rows(v1::TerminalDiffRows {
            full_context,
            rows: vec![v1::TerminalDiffRow {
                kind,
                text,
                old_line_number: None,
                new_line_number: Some(1),
                syntax: Vec::new(),
            }],
        })
    }
    #[test]
    fn rejects_partial_out_of_order_and_unknown_stream_data() {
        assert_eq!(started().finish(), Err(SnapshotError::Invalid));
        let mut decoder = SnapshotDecoder::default();
        assert_eq!(
            accept(&mut decoder, rows(4, "new".into(), false)),
            Err(SnapshotError::Invalid)
        );
        let mut decoder = started();
        assert_eq!(
            accept(&mut decoder, rows(999, "new".into(), false)),
            Err(SnapshotError::Invalid)
        );
        let mut decoder = started();
        accept(&mut decoder, rows(4, "new".into(), true)).unwrap();
        assert_eq!(
            accept(&mut decoder, rows(4, "new".into(), false)),
            Err(SnapshotError::Invalid)
        );
        for status in [v1::ViewerFileStatus::Unspecified as i32, 999] {
            let mut decoder = started();
            assert_eq!(
                accept(
                    &mut decoder,
                    Event::File(v1::TerminalDiffFile {
                        path: "b.rs".into(),
                        status,
                        ..Default::default()
                    })
                ),
                Err(SnapshotError::Invalid)
            );
        }
    }
    #[test]
    fn rejects_oversized_source_and_duplicate_paths() {
        let mut decoder = started();
        assert_eq!(
            accept(
                &mut decoder,
                rows(4, "x".repeat(terminal_diff::ROW_BYTES_MAX + 1), false)
            ),
            Err(SnapshotError::TooLarge)
        );
        let mut decoder = started();
        accept(
            &mut decoder,
            Event::File(v1::TerminalDiffFile {
                path: "a.rs".into(),
                status: v1::ViewerFileStatus::Modified as i32,
                added: 0,
                removed: 0,
            }),
        )
        .unwrap();
        accept(&mut decoder, Event::Completed(v1::Empty {})).unwrap();
        assert_eq!(decoder.finish(), Err(SnapshotError::Invalid));
    }

    #[test]
    fn rejects_invalid_syntax_ranges_and_classes() {
        for (start, end, class) in [(0, 1, 1), (1, 2, 1), (0, 3, 1), (0, 2, 999)] {
            let mut decoder = started();
            let event = Event::Rows(v1::TerminalDiffRows {
                full_context: false,
                rows: vec![v1::TerminalDiffRow {
                    kind: v1::TerminalDiffRowKind::Added as i32,
                    text: "α".into(),
                    syntax: vec![v1::ViewerCodeSpan {
                        byte_start: start,
                        byte_end: end,
                        syntax_class: class,
                        changed: false,
                    }],
                    ..Default::default()
                }],
            });
            assert_eq!(accept(&mut decoder, event), Err(SnapshotError::Invalid));
        }
    }

    fn commit(seed: char, subject: &str) -> ViewerCommitSummary {
        ViewerCommitSummary {
            id: seed.to_string().repeat(40).parse().unwrap(),
            subject: subject.into(),
            body: format!("{subject} body"),
            committed_at: "2026-10-06T12:00:00-03:00".try_into().unwrap(),
            is_merge: seed == 'b',
        }
    }

    fn commits_event(commits: &[ViewerCommitSummary]) -> Event {
        Event::Commits(v1::TerminalDiffCommits {
            commits: commits.iter().map(encode_commit).collect(),
        })
    }

    fn header_showing(shown: Option<v1::terminal_changes::Shown>) -> SnapshotDecoder {
        let mut decoder = SnapshotDecoder::default();
        accept(
            &mut decoder,
            Event::Header(v1::TerminalDiffHeader {
                title: "Review".into(),
                changes: shown.map(|shown| v1::TerminalChanges { shown: Some(shown) }),
                ..Default::default()
            }),
        )
        .unwrap();
        decoder
    }

    fn header_selecting(selected: Option<&str>) -> SnapshotDecoder {
        header_showing(selected.map(|id| v1::terminal_changes::Shown::Commit(id.to_owned())))
    }

    #[test]
    fn commits_round_trip_in_batches_with_their_selection() {
        let commits = [commit('a', "Add parser"), commit('b', "Merge branch")];
        let mut decoder = header_selecting(Some(&"b".repeat(40)));
        accept(&mut decoder, commits_event(&commits[..1])).unwrap();
        accept(&mut decoder, commits_event(&commits[1..])).unwrap();
        accept(&mut decoder, Event::Completed(v1::Empty {})).unwrap();
        let snapshot = decoder.finish().unwrap();
        assert_eq!(snapshot.commits().list(), commits);
        assert_eq!(
            snapshot.commits().shown(),
            &TerminalChanges::Commit(commits[1].id.clone())
        );
    }

    #[test]
    fn every_shown_change_round_trips_and_a_shown_commit_must_be_listed() {
        let commits = [commit('a', "Add parser")];
        for shown in [
            TerminalChanges::Comparison,
            TerminalChanges::Commit(commits[0].id.clone()),
            TerminalChanges::Uncommitted,
        ] {
            assert_eq!(decode_changes(encode_changes(&shown)), Ok(shown.clone()));
            let mut decoder =
                header_showing(encode_changes(&shown).and_then(|changes| changes.shown));
            accept(&mut decoder, commits_event(&commits)).unwrap();
            accept(&mut decoder, Event::Completed(v1::Empty {})).unwrap();
            assert_eq!(decoder.finish().unwrap().commits().shown(), &shown);
        }
        assert_eq!(
            decode_changes(Some(v1::TerminalChanges { shown: None })),
            Err(SnapshotError::Invalid)
        );
        assert_eq!(
            TerminalCommits::try_new(Vec::new(), TerminalChanges::Commit(commits[0].id.clone())),
            Err(SnapshotError::Invalid)
        );
        assert!(TerminalCommits::try_new(Vec::new(), TerminalChanges::Uncommitted).is_ok());
    }

    #[test]
    fn rejects_misplaced_partial_or_unlisted_commits() {
        let commits = [commit('a', "Add parser")];
        let mut decoder = started();
        assert_eq!(
            accept(&mut decoder, commits_event(&commits)),
            Err(SnapshotError::Invalid)
        );
        let mut decoder = header_selecting(None);
        assert_eq!(
            accept(&mut decoder, commits_event(&[])),
            Err(SnapshotError::Invalid)
        );
        let mut decoder = header_selecting(None);
        let mut omitted = encode_commit(&commits[0]);
        omitted.body_omitted = true;
        assert_eq!(
            accept(
                &mut decoder,
                Event::Commits(v1::TerminalDiffCommits {
                    commits: vec![omitted]
                })
            ),
            Err(SnapshotError::Invalid)
        );
        for (selected, listed) in [
            (Some("c".repeat(40)), commits.to_vec()),
            (Some("HEAD".to_owned()), commits.to_vec()),
            (None, vec![commits[0].clone(), commits[0].clone()]),
        ] {
            let mut decoder = header_selecting(selected.as_deref());
            accept(&mut decoder, commits_event(&listed)).unwrap();
            accept(&mut decoder, Event::Completed(v1::Empty {})).unwrap();
            assert_eq!(decoder.finish(), Err(SnapshotError::Invalid));
        }
    }

    #[test]
    fn commits_count_against_the_snapshot_budget() {
        let mut decoder = header_selecting(None);
        let batch = (0..terminal_diff::BATCH_COMMITS_MAX)
            .map(|_| encode_commit(&commit('a', "Add parser")))
            .collect::<Vec<_>>();
        for _ in 0..terminal_diff::SNAPSHOT_COMMITS_MAX / terminal_diff::BATCH_COMMITS_MAX {
            accept(
                &mut decoder,
                Event::Commits(v1::TerminalDiffCommits {
                    commits: batch.clone(),
                }),
            )
            .unwrap();
        }
        assert_eq!(
            accept(&mut decoder, commits_event(&[commit('b', "One more")])),
            Err(SnapshotError::TooLarge)
        );
        let mut decoder = header_selecting(None);
        assert_eq!(
            accept(
                &mut decoder,
                Event::Commits(v1::TerminalDiffCommits {
                    commits: vec![batch[0].clone(); terminal_diff::BATCH_COMMITS_MAX + 1],
                })
            ),
            Err(SnapshotError::Invalid)
        );
        let mut decoder = header_selecting(None);
        let mut long = commit('a', "Long message");
        long.body = "x".repeat(terminal_diff::ROW_BYTES_MAX + 1);
        assert_eq!(
            accept(&mut decoder, commits_event(&[long])),
            Err(SnapshotError::TooLarge)
        );
    }

    #[test]
    fn header_checkout_round_trips_and_rejects_malformed_values() {
        let checkout = TerminalCheckout {
            repository: PathBuf::from("//fixture.invalid/repositories/example")
                .try_into()
                .unwrap(),
            branch: "feature".to_owned().try_into().unwrap(),
        };
        let header = |checkout| {
            Event::Header(v1::TerminalDiffHeader {
                title: "Review".into(),
                checkout: Some(checkout),
                ..Default::default()
            })
        };
        let mut decoder = SnapshotDecoder::default();
        accept(&mut decoder, header(encode_checkout(&checkout))).unwrap();
        accept(&mut decoder, Event::Completed(v1::Empty {})).unwrap();
        assert_eq!(decoder.finish().unwrap().checkout(), Some(&checkout));

        for malformed in [
            v1::TerminalCheckout {
                repository: "relative".into(),
                ..encode_checkout(&checkout)
            },
            v1::TerminalCheckout {
                branch: String::new(),
                ..encode_checkout(&checkout)
            },
        ] {
            let mut decoder = SnapshotDecoder::default();
            assert_eq!(
                accept(&mut decoder, header(malformed)),
                Err(SnapshotError::Invalid)
            );
        }
    }
}
