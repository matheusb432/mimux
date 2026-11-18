use std::time::Duration;

use gtl_wire::{
    proto::terminal_diff::{SnapshotDecoder, decode_row, encode_read_terminal_diff},
    terminal_diff::{
        BATCH_ROWS_MAX, MESSAGE_BYTES_MAX, ReadTerminalDiff, Row, SnapshotBudget, SnapshotError,
        pages::{FileLayout, Manifest, PAGE_BYTES_MAX, RowWindow, SEARCH_BYTES_MAX},
    },
    v1::{self, read_terminal_pages_request, read_terminal_pages_response::Event},
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use super::{ClientError, GtlClient, TerminalDiffError};

pub struct TerminalPageSession {
    sender: mpsc::Sender<v1::ReadTerminalPagesRequest>,
    stream: tonic::Streaming<v1::ReadTerminalPagesResponse>,
    layouts: Vec<FileLayout>,
    sequence: u64,
    failed: bool,
}

pub struct OpenedTerminalPages {
    pub session: TerminalPageSession,
    pub manifest: Manifest,
    pub initial: Vec<(RowWindow, Vec<Row>)>,
    pub position: Option<(usize, usize)>,
}

impl GtlClient {
    pub async fn open_terminal_pages(
        &self,
        comparison: &ReadTerminalDiff,
        full: bool,
        changes_first: bool,
        anchor: Option<gtl_wire::terminal_diff::pages::RowAnchor>,
    ) -> Result<OpenedTerminalPages, TerminalDiffError> {
        let mut client =
            v1::terminal_diff_service_client::TerminalDiffServiceClient::new(self.channel.clone())
                .max_encoding_message_size(super::super::MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MESSAGE_BYTES_MAX);
        let (sender, receiver) = mpsc::channel(1);
        let anchor = anchor.map(|anchor| v1::TerminalRowAnchor {
            path: anchor.path,
            old_line_number: anchor.old_line_number,
            new_line_number: anchor.new_line_number,
        });
        sender
            .send(v1::ReadTerminalPagesRequest {
                sequence: 0,
                request: Some(read_terminal_pages_request::Request::Open(
                    v1::TerminalPagesOpen {
                        comparison: Some(encode_read_terminal_diff(comparison)),
                        full_context: full,
                        changes_first,
                        anchor,
                    },
                )),
            })
            .await
            .map_err(|_| unavailable())?;
        let mut request = tonic::Request::new(ReceiverStream::new(receiver));
        request.set_timeout(Duration::from_hours(24));
        let operation = async {
            let stream = client
                .read_terminal_pages(request)
                .await
                .map_err(ClientError::from)?
                .into_inner();
            gtl_stage_trace::mark!("pages.client.stream_open");
            let mut session = TerminalPageSession {
                sender,
                stream,
                layouts: Vec::new(),
                sequence: 0,
                failed: false,
            };
            let mut decoded = ManifestDecoder::default();
            while !decoded.accept(session.receive().await?)? {
                gtl_stage_trace::mark!("pages.client.event");
            }
            gtl_stage_trace::mark!("pages.client.completed");
            let manifest = Manifest::try_new(decoded.summary.finish()?, decoded.layouts)?;
            session.layouts = manifest.layouts().to_vec();
            Ok(OpenedTerminalPages {
                session,
                manifest,
                initial: decoded.initial,
                position: decoded.position,
            })
        };
        tokio::time::timeout(Duration::from_secs(120), operation)
            .await
            .map_err(|_| unavailable())?
    }
}

impl TerminalPageSession {
    pub async fn copy(
        &mut self,
        selection: &gtl_wire::terminal_diff::pages::CopySelection,
    ) -> Result<String, TerminalDiffError> {
        self.request(read_terminal_pages_request::Request::Copy(
            gtl_wire::proto::terminal_diff::encode_copy_selection(selection)?,
        ))
        .await?;
        let result = tokio::time::timeout(Duration::from_secs(120), self.receive_copy())
            .await
            .map_err(|_| unavailable())
            .and_then(|result| result);
        self.failed =
            result.is_err() && !matches!(result, Err(TerminalDiffError::SelectionTooLarge));
        result
    }

    async fn receive_copy(&mut self) -> Result<String, TerminalDiffError> {
        let result = match self.receive().await? {
            Event::Copied(text) if text.len() <= gtl_wire::terminal_diff::pages::COPY_BYTES_MAX => {
                Ok(text)
            }
            Event::CopyTooLarge(_) => Err(TerminalDiffError::SelectionTooLarge),
            _ => return Err(SnapshotError::Invalid.into()),
        };
        if !matches!(self.receive().await?, Event::Completed(_)) {
            return Err(SnapshotError::Invalid.into());
        }
        result
    }
    /// A cancelled or failed read closes this session; discard it before another request.
    pub async fn rows(&mut self, window: RowWindow) -> Result<Vec<Row>, TerminalDiffError> {
        validate_window(&self.layouts, window)?;
        self.request(read_terminal_pages_request::Request::Rows(
            v1::TerminalRowWindow {
                file: u32::try_from(window.file()).map_err(|_| SnapshotError::Invalid)?,
                start: u32::try_from(window.start()).map_err(|_| SnapshotError::Invalid)?,
                count: u32::try_from(window.count()).map_err(|_| SnapshotError::Invalid)?,
            },
        ))
        .await?;
        let result = tokio::time::timeout(Duration::from_secs(120), self.receive_rows(window))
            .await
            .map_err(|_| unavailable())
            .and_then(|result| result);
        self.failed = result.is_err();
        result
    }

    async fn receive_rows(&mut self, window: RowWindow) -> Result<Vec<Row>, TerminalDiffError> {
        let mut output = Vec::new();
        let mut budget = SnapshotBudget::default();
        let mut bytes = 0;
        loop {
            let batch = match self.receive().await? {
                Event::Rows(batch) => batch,
                Event::Completed(_) if !output.is_empty() => return Ok(output),
                _ => return Err(SnapshotError::Invalid.into()),
            };
            let (received, rows) = decode_rows(&self.layouts, batch, &mut budget)?;
            if received.file() != window.file()
                || received.start() != window.start() + output.len()
                || output.len() + rows.len() > window.count()
            {
                return Err(SnapshotError::Invalid.into());
            }
            bytes += rows.iter().map(Row::storage_bytes).sum::<usize>();
            if bytes > PAGE_BYTES_MAX {
                return Err(SnapshotError::TooLarge.into());
            }
            output.extend(rows);
        }
    }

    pub async fn search(&mut self, query: &str) -> Result<Vec<Vec<usize>>, TerminalDiffError> {
        if query.is_empty() || query.len() > SEARCH_BYTES_MAX {
            return Err(SnapshotError::Invalid.into());
        }
        self.request(read_terminal_pages_request::Request::Search(
            query.to_owned(),
        ))
        .await?;
        let result = tokio::time::timeout(Duration::from_secs(120), self.receive_search())
            .await
            .map_err(|_| unavailable())
            .and_then(|result| result);
        self.failed = result.is_err();
        result
    }

    async fn receive_search(&mut self) -> Result<Vec<Vec<usize>>, TerminalDiffError> {
        let mut matches = vec![Vec::<usize>::new(); self.layouts.len()];
        loop {
            let entries = match self.receive().await? {
                Event::Matches(found) => vec![v1::TerminalPageBatchEntry {
                    content: Some(v1::terminal_page_batch_entry::Content::Matches(found)),
                }],
                Event::Batch(batch)
                    if !batch.entries.is_empty()
                        && batch.entries.len()
                            <= gtl_wire::terminal_diff::pages::BATCH_ENTRIES_MAX =>
                {
                    batch.entries
                }
                Event::Completed(_) => return Ok(matches),
                _ => return Err(SnapshotError::Invalid.into()),
            };
            append_search_batch(&mut matches, &self.layouts, entries)?;
        }
    }

    async fn request(
        &mut self,
        request: read_terminal_pages_request::Request,
    ) -> Result<(), TerminalDiffError> {
        if self.failed {
            return Err(unavailable());
        }
        self.failed = true;
        self.sequence = self.sequence.checked_add(1).ok_or(SnapshotError::Invalid)?;
        self.sender
            .send(v1::ReadTerminalPagesRequest {
                sequence: self.sequence,
                request: Some(request),
            })
            .await
            .map_err(|_| unavailable())
    }

    async fn receive(&mut self) -> Result<Event, TerminalDiffError> {
        let response = self
            .stream
            .message()
            .await
            .map_err(ClientError::from)?
            .ok_or(SnapshotError::Invalid)?;
        if response.sequence != self.sequence {
            return Err(SnapshotError::Invalid.into());
        }
        Ok(response.event.ok_or(SnapshotError::Invalid)?)
    }
}

fn unavailable() -> TerminalDiffError {
    ClientError::from(tonic::Status::unavailable(
        "terminal comparison is no longer available; refresh to reopen it",
    ))
    .into()
}

fn decode_rows(
    layouts: &[FileLayout],
    batch: v1::TerminalPageRows,
    budget: &mut SnapshotBudget,
) -> Result<(RowWindow, Vec<Row>), SnapshotError> {
    let window = RowWindow::try_new(batch.file as usize, batch.start as usize, batch.rows.len())?;
    validate_window(layouts, window)?;
    let rows = batch
        .rows
        .into_iter()
        .map(|row| {
            let row = decode_row(row)?;
            budget.add_row(&row)?;
            Ok(row)
        })
        .collect::<Result<_, SnapshotError>>()?;
    Ok((window, rows))
}

fn validate_window(layouts: &[FileLayout], window: RowWindow) -> Result<(), SnapshotError> {
    let layout = layouts.get(window.file()).ok_or(SnapshotError::Invalid)?;
    if window.start() + window.count() > layout.rows() {
        return Err(SnapshotError::Invalid);
    }
    Ok(())
}

#[derive(Default)]
struct ManifestDecoder {
    summary: SnapshotDecoder,
    metadata_done: bool,
    layout_pending: bool,
    layout_parts: Option<(usize, u32, Vec<usize>)>,
    layouts: Vec<FileLayout>,
    row_count: usize,
    initial: Vec<(RowWindow, Vec<Row>)>,
    initial_rows: usize,
    initial_bytes: usize,
    position: Option<(usize, usize)>,
    budget: SnapshotBudget,
}

impl ManifestDecoder {
    fn accept(&mut self, event: Event) -> Result<bool, SnapshotError> {
        match event {
            Event::Batch(metadata) if !self.metadata_done => self.metadata(metadata)?,
            Event::Summary(summary) if !self.metadata_done && !self.layout_pending => {
                if matches!(
                    summary.event,
                    Some(v1::read_terminal_diff_response::Event::Rows(_))
                ) {
                    return Err(SnapshotError::Invalid);
                }
                self.layout_pending = matches!(
                    summary.event,
                    Some(v1::read_terminal_diff_response::Event::File(_))
                );
                self.metadata_done = matches!(
                    summary.event,
                    Some(v1::read_terminal_diff_response::Event::Completed(_))
                );
                self.summary.accept(summary)?;
            }
            Event::Layout(layout) if self.layout_pending => self.layout(layout)?,
            Event::Rows(batch) if self.metadata_done => self.rows(batch)?,
            Event::Position(window) if self.metadata_done && self.position.is_none() => {
                let window = RowWindow::try_new(
                    window.file as usize,
                    window.start as usize,
                    window.count as usize,
                )?;
                if window.count() != 1 {
                    return Err(SnapshotError::Invalid);
                }
                validate_window(&self.layouts, window)?;
                self.position = Some((window.file(), window.start()));
            }
            Event::Completed(_) if self.metadata_done => return Ok(true),
            _ => return Err(SnapshotError::Invalid),
        }
        Ok(false)
    }

    fn metadata(&mut self, metadata: v1::TerminalPageBatch) -> Result<(), SnapshotError> {
        if metadata.entries.is_empty()
            || metadata.entries.len() > gtl_wire::terminal_diff::pages::BATCH_ENTRIES_MAX
        {
            return Err(SnapshotError::Invalid);
        }
        for entry in metadata.entries {
            let event = match entry.content.ok_or(SnapshotError::Invalid)? {
                v1::terminal_page_batch_entry::Content::Summary(summary) => Event::Summary(summary),
                v1::terminal_page_batch_entry::Content::Layout(layout) => Event::Layout(layout),
                v1::terminal_page_batch_entry::Content::Matches(_) => {
                    return Err(SnapshotError::Invalid);
                }
            };
            self.accept(event)?;
        }
        Ok(())
    }

    fn layout(&mut self, layout: v1::TerminalFileLayout) -> Result<(), SnapshotError> {
        if layout.rows as usize > gtl_wire::terminal_diff::SNAPSHOT_ROWS_MAX {
            return Err(SnapshotError::TooLarge);
        }
        let (rows, maximum, hunks) = self
            .layout_parts
            .get_or_insert_with(|| (layout.rows as usize, layout.line_number_max, Vec::new()));
        if *rows != layout.rows as usize
            || *maximum != layout.line_number_max
            || hunks.len() + layout.hunks.len() > *rows
        {
            return Err(SnapshotError::Invalid);
        }
        hunks.extend(layout.hunks.into_iter().map(|row| row as usize));
        if layout.finished {
            self.row_count += *rows;
            if self.row_count > gtl_wire::terminal_diff::SNAPSHOT_ROWS_MAX {
                return Err(SnapshotError::TooLarge);
            }
            self.layouts
                .push(FileLayout::try_new(*rows, std::mem::take(hunks), *maximum)?);
            self.layout_parts = None;
            self.layout_pending = false;
        }
        Ok(())
    }

    fn rows(&mut self, batch: v1::TerminalPageRows) -> Result<(), SnapshotError> {
        let (window, rows) = decode_rows(&self.layouts, batch, &mut self.budget)?;
        self.initial_rows += rows.len();
        self.initial_bytes += rows.iter().map(Row::storage_bytes).sum::<usize>();
        if self.initial_rows > BATCH_ROWS_MAX || self.initial_bytes > PAGE_BYTES_MAX {
            return Err(SnapshotError::TooLarge);
        }
        if self
            .initial
            .iter()
            .rev()
            .find(|(previous, _)| previous.file() == window.file())
            .is_some_and(|(previous, rows)| previous.start() + rows.len() != window.start())
        {
            return Err(SnapshotError::Invalid);
        }
        self.initial.push((window, rows));
        Ok(())
    }
}

fn append_search_batch(
    matches: &mut [Vec<usize>],
    layouts: &[FileLayout],
    entries: Vec<v1::TerminalPageBatchEntry>,
) -> Result<(), SnapshotError> {
    for entry in entries {
        let Some(v1::terminal_page_batch_entry::Content::Matches(found)) = entry.content else {
            return Err(SnapshotError::Invalid);
        };
        let file = found.file as usize;
        let layout = layouts.get(file).ok_or(SnapshotError::Invalid)?;
        append_matches(&mut matches[file], layout.rows(), found.rows)?;
    }
    Ok(())
}

fn append_matches(
    target: &mut Vec<usize>,
    maximum: usize,
    rows: Vec<u32>,
) -> Result<(), SnapshotError> {
    for row in rows {
        let row = row as usize;
        if row >= maximum || target.last().is_some_and(|&last| row <= last) {
            return Err(SnapshotError::Invalid);
        }
        target.push(row);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(event: v1::read_terminal_diff_response::Event) -> Event {
        Event::Summary(v1::ReadTerminalDiffResponse { event: Some(event) })
    }

    fn manifest(rows: u32) -> ManifestDecoder {
        use v1::read_terminal_diff_response;
        let mut decoder = ManifestDecoder::default();
        decoder
            .accept(summary(read_terminal_diff_response::Event::Header(
                v1::TerminalDiffHeader {
                    title: "comparison".into(),
                    ..Default::default()
                },
            )))
            .unwrap();
        decoder
            .accept(summary(read_terminal_diff_response::Event::File(
                v1::TerminalDiffFile {
                    path: "source.txt".into(),
                    status: v1::ViewerFileStatus::Modified as i32,
                    ..Default::default()
                },
            )))
            .unwrap();
        decoder
            .accept(Event::Layout(v1::TerminalFileLayout {
                rows,
                line_number_max: rows,
                finished: true,
                ..Default::default()
            }))
            .unwrap();
        decoder
            .accept(summary(read_terminal_diff_response::Event::Completed(
                v1::Empty {},
            )))
            .unwrap();
        decoder
    }

    fn rows(start: u32, count: usize) -> Event {
        Event::Rows(v1::TerminalPageRows {
            file: 0,
            start,
            rows: (0..count)
                .map(|_| v1::TerminalDiffRow {
                    kind: v1::TerminalDiffRowKind::Added as i32,
                    text: "source".into(),
                    ..Default::default()
                })
                .collect(),
        })
    }

    #[test]
    fn initial_content_rejects_overlapping_out_of_range_and_excess_rows() {
        let mut decoder = manifest(10_000);
        decoder.accept(rows(0, BATCH_ROWS_MAX)).unwrap();
        assert_eq!(decoder.accept(rows(128, 1)), Err(SnapshotError::TooLarge));
        let mut decoder = manifest(10);
        decoder.accept(rows(0, 1)).unwrap();
        assert_eq!(decoder.accept(rows(0, 1)), Err(SnapshotError::Invalid));
        assert_eq!(
            manifest(10).accept(rows(10, 1)),
            Err(SnapshotError::Invalid)
        );
        assert_eq!(
            manifest(10).accept(Event::Position(v1::TerminalRowWindow {
                file: 1,
                start: 0,
                count: 1
            })),
            Err(SnapshotError::Invalid)
        );
    }

    #[test]
    fn manifest_rejects_rows_before_metadata_and_unsorted_hunk_positions() {
        let mut decoder = ManifestDecoder::default();
        assert_eq!(decoder.accept(rows(0, 1)), Err(SnapshotError::Invalid));
        assert_eq!(
            FileLayout::try_new(100, vec![50, 49], 100),
            Err(SnapshotError::Invalid)
        );
        assert_eq!(
            FileLayout::try_new(100, vec![50, 50], 100),
            Err(SnapshotError::Invalid)
        );
        assert_eq!(
            FileLayout::try_new(100, vec![100], 100),
            Err(SnapshotError::Invalid)
        );
        assert_eq!(
            FileLayout::try_new(
                gtl_wire::terminal_diff::SNAPSHOT_ROWS_MAX + 1,
                Vec::new(),
                1
            ),
            Err(SnapshotError::TooLarge)
        );
    }
}
