use std::{
    cmp::Reverse,
    sync::Arc,
    time::{Duration, Instant},
};

use gtl_application::diffs::open_terminal_pages::{self, PageCancellation, TerminalPages};
use gtl_models::failure::{Failure, ViewerFailure};
use gtl_wire::{
    terminal_diff::{BATCH_ROWS_MAX, MESSAGE_BYTES_MAX, Row, pages::RowWindow},
    v1::{self, read_terminal_pages_request, read_terminal_pages_response::Event},
};
use prost::Message as _;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Response, Status, Streaming};

use super::{TerminalDiffGrpcService, invalid_request, run_git_read, status, unexpected};
use crate::services::status::GrpcResultExt as _;

type Sender = mpsc::Sender<Result<v1::ReadTerminalPagesResponse, Status>>;

/// What one session's blocking work draws on. Each piece of work keeps the session's reader permit
/// until it has returned, so a session it outlives still counts against the reader limit.
struct SessionWork {
    workers: Arc<Semaphore>,
    reader: Arc<OwnedSemaphorePermit>,
    read_deadline: Duration,
}

pub(super) fn read(
    service: &TerminalDiffGrpcService,
    mut input: Streaming<v1::ReadTerminalPagesRequest>,
) -> Result<Response<ReceiverStream<Result<v1::ReadTerminalPagesResponse, Status>>>, Status> {
    gtl_stage_trace::mark!("pages.rpc.start");
    let reader = service
        .readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| status(&Failure::Busy))?;
    let state = service.state.clone();
    let workers = SessionWork {
        workers: service.workers.clone(),
        reader: Arc::new(reader),
        read_deadline: service.read_deadline,
    };
    let (sender, receiver) = mpsc::channel(2);
    tokio::spawn(async move {
        let cancellation = PageCancellation::default();
        let operation = run(state, &workers, &mut input, &sender, &cancellation);
        tokio::select! {
            () = sender.closed() => {},
            result = tokio::time::timeout(Duration::from_hours(24), operation) => {
                let result = result.unwrap_or_else(|_| Err(status(&Failure::Unavailable)));
                if let Err(error) = result { let _ = tokio::time::timeout(Duration::from_secs(1), sender.send(Err(error))).await; }
            }
        }
        cancellation.cancel();
    });
    Ok(Response::new(ReceiverStream::new(receiver)))
}

async fn run(
    state: crate::state::AppState,
    workers: &SessionWork,
    input: &mut Streaming<v1::ReadTerminalPagesRequest>,
    sender: &Sender,
    cancellation: &PageCancellation,
) -> Result<(), Status> {
    let first = receive(input, Duration::from_secs(10))
        .await?
        .ok_or_else(|| invalid_request("open"))?;
    let Some(read_terminal_pages_request::Request::Open(open)) = first.request else {
        return Err(invalid_request("open"));
    };
    if first.sequence != 0 {
        return Err(invalid_request("sequence"));
    }
    let comparison = super::read_request(
        open.comparison
            .ok_or_else(|| invalid_request("comparison"))?,
    )?;
    let anchor = open
        .anchor
        .map(|anchor| gtl_wire::terminal_diff::pages::RowAnchor {
            path: anchor.path,
            old_line_number: anchor.old_line_number,
            new_line_number: anchor.new_line_number,
        });
    if anchor
        .as_ref()
        .is_some_and(|anchor| anchor.path.len() > gtl_wire::terminal_diff::ROW_BYTES_MAX)
    {
        return Err(invalid_request("anchor"));
    }
    gtl_stage_trace::mark!("pages.open.received");
    let source = work(workers, move || {
        gtl_stage_trace::mark!("pages.blocking.start");
        open_terminal_pages::execute(
            &open_terminal_pages::OpenTerminalPages {
                comparison: &comparison,
                full: open.full_context,
            },
            &state.git,
            &state.database,
            &state.database,
        )
        .into_grpc()
    })
    .await?;
    gtl_stage_trace::mark!("pages.source.ready");
    let source = Arc::new(source);
    send_manifest(sender, &source).await?;
    gtl_stage_trace::mark!("pages.manifest.sent");
    send_initial(
        sender,
        workers,
        &source,
        open.changes_first,
        anchor.as_ref(),
        cancellation,
    )
    .await?;
    gtl_stage_trace::mark!("pages.initial.sent");
    send(sender, 0, Event::Completed(v1::Empty {})).await?;
    gtl_stage_trace::mark!("pages.completed.sent");
    for sequence in 1..u64::MAX {
        let Some(request) = receive(input, Duration::from_hours(1)).await? else {
            return Ok(());
        };
        if request.sequence != sequence {
            return Err(invalid_request("sequence"));
        }
        serve_request(sender, workers, &source, request, cancellation).await?;
        send(sender, sequence, Event::Completed(v1::Empty {})).await?;
    }
    Ok(())
}

async fn send_initial(
    sender: &Sender,
    workers: &SessionWork,
    source: &Arc<TerminalPages>,
    changes_first: bool,
    anchor: Option<&gtl_wire::terminal_diff::pages::RowAnchor>,
    cancellation: &PageCancellation,
) -> Result<(), Status> {
    let mut order = (0..source.manifest().layouts().len()).collect::<Vec<_>>();
    if changes_first {
        order.sort_by_key(|&file| {
            let file = &source.manifest().summary().files()[file];
            Reverse(file.added.saturating_add(file.removed))
        });
    }
    let position = anchor.and_then(|anchor| source.locate(anchor));
    if let Some((file, row)) = position {
        order.retain(|&candidate| candidate != file);
        order.insert(0, file);
        if source.manifest().layouts()[file].rows() > 0
            && anchor.is_some_and(|anchor| {
                anchor.old_line_number.is_some() || anchor.new_line_number.is_some()
            })
        {
            send(
                sender,
                0,
                Event::Position(v1::TerminalRowWindow {
                    file: encode_index(file)?,
                    start: encode_index(row)?,
                    count: 1,
                }),
            )
            .await?;
        }
    }
    let mut remaining = BATCH_ROWS_MAX;
    let mut bytes = 0;
    for file in order {
        let start = position
            .filter(|&(selected, _)| selected == file)
            .map_or(0, |(_, row)| row.saturating_sub(16));
        let count = (source.manifest().layouts()[file].rows() - start).min(remaining);
        if count == 0 {
            continue;
        }
        let window = RowWindow::try_new(file, start, count).map_err(|_| invalid_request("rows"))?;
        let rows = read_rows(workers, source, window, cancellation).await?;
        let available = rows.len();
        let rows = rows
            .into_iter()
            .take_while(|row| {
                if bytes + row.storage_bytes() > gtl_wire::terminal_diff::pages::PAGE_BYTES_MAX {
                    return false;
                }
                bytes += row.storage_bytes();
                true
            })
            .collect::<Vec<_>>();
        let limited = rows.len() != available;
        remaining -= rows.len();
        send_rows(sender, 0, window, rows).await?;
        if remaining == 0 || limited || available < count {
            break;
        }
    }
    Ok(())
}

async fn serve_request(
    sender: &Sender,
    workers: &SessionWork,
    source: &Arc<TerminalPages>,
    request: v1::ReadTerminalPagesRequest,
    cancellation: &PageCancellation,
) -> Result<(), Status> {
    let sequence = request.sequence;
    match request.request {
        Some(read_terminal_pages_request::Request::Rows(window)) => {
            let window = RowWindow::try_new(
                window.file as usize,
                window.start as usize,
                window.count as usize,
            )
            .map_err(|_| invalid_request("rows"))?;
            let rows = read_rows(workers, source, window, cancellation).await?;
            send_rows(sender, sequence, window, rows).await?;
        }
        Some(read_terminal_pages_request::Request::Search(query)) => {
            let source = source.clone();
            let cancellation = cancellation.clone();
            let found = work(workers, move || {
                source.search(&query, &cancellation).into_grpc()
            })
            .await?;
            send_matches(sender, sequence, found).await?;
        }
        Some(read_terminal_pages_request::Request::Copy(selection)) => {
            let selection = gtl_wire::proto::terminal_diff::decode_copy_selection(selection)
                .map_err(|_| invalid_request("selection"))?;
            let source = source.clone();
            let cancellation = cancellation.clone();
            let copied = work(workers, move || Ok(source.copy(&selection, &cancellation))).await?;
            let event = match copied {
                Ok(text) => Event::Copied(text),
                Err(gtl_application::diffs::read_terminal_diff::ReadTerminalDiffError::SelectionTooLarge) => Event::CopyTooLarge(v1::Empty {}),
                Err(error) => return Err(super::super::status::status(&error)),
            };
            send(sender, sequence, event).await?;
        }
        _ => return Err(invalid_request("request")),
    }
    Ok(())
}

async fn send_matches(
    sender: &Sender,
    sequence: u64,
    found: Vec<Vec<usize>>,
) -> Result<(), Status> {
    let mut batch = Batch::new(sender, sequence);
    for (file, rows) in found.into_iter().enumerate() {
        for rows in rows.chunks(8192) {
            batch
                .push(v1::terminal_page_batch_entry::Content::Matches(
                    v1::TerminalPageMatches {
                        file: encode_index(file)?,
                        rows: rows
                            .iter()
                            .copied()
                            .map(encode_index)
                            .collect::<Result<_, _>>()?,
                    },
                ))
                .await?;
        }
    }
    batch.flush().await
}

fn encode_index(index: usize) -> Result<u32, Status> {
    u32::try_from(index).map_err(|_| status(&ViewerFailure::ResponseTooLarge))
}

async fn receive(
    input: &mut Streaming<v1::ReadTerminalPagesRequest>,
    limit: Duration,
) -> Result<Option<v1::ReadTerminalPagesRequest>, Status> {
    tokio::time::timeout(limit, input.message())
        .await
        .map_err(|_| status(&Failure::Unavailable))?
}

async fn work<T: Send + 'static>(
    workers: &SessionWork,
    run: impl FnOnce() -> Result<T, Status> + Send + 'static,
) -> Result<T, Status> {
    let permit = tokio::time::timeout(
        Duration::from_secs(5),
        workers.workers.clone().acquire_owned(),
    )
    .await
    .map_err(|_| status(&Failure::Busy))?
    .map_err(|_| status(&Failure::Unavailable))?;
    let reader = workers.reader.clone();
    let deadline = Instant::now() + workers.read_deadline;
    tokio::time::timeout(
        workers.read_deadline,
        run_git_read(deadline, "read terminal page", move || {
            let _permits = (permit, reader);
            run()
        }),
    )
    .await
    .map_err(|_| status(&Failure::Unavailable))?
}

async fn read_rows(
    workers: &SessionWork,
    source: &Arc<TerminalPages>,
    window: RowWindow,
    cancellation: &PageCancellation,
) -> Result<Vec<Row>, Status> {
    let source = source.clone();
    let cancellation = cancellation.clone();
    work(workers, move || {
        source.rows(window, &cancellation).into_grpc()
    })
    .await
}

async fn send(sender: &Sender, sequence: u64, event: Event) -> Result<(), Status> {
    let response = v1::ReadTerminalPagesResponse {
        sequence,
        event: Some(event),
    };
    if response.encoded_len() > MESSAGE_BYTES_MAX {
        return Err(status(&ViewerFailure::ResponseTooLarge));
    }
    tokio::time::timeout(Duration::from_secs(30), sender.send(Ok(response)))
        .await
        .map_err(|_| status(&Failure::Unavailable))?
        .map_err(|_| status(&Failure::Unavailable))
}

async fn send_manifest(sender: &Sender, source: &TerminalPages) -> Result<(), Status> {
    let (summary_sender, mut summary_receiver) = mpsc::channel(2);
    let consume = async {
        let mut metadata = Batch::new(sender, 0);
        let mut file = 0;
        while let Some(summary) = summary_receiver.recv().await {
            let summary: v1::ReadTerminalDiffResponse = summary?;
            let is_file = matches!(
                summary.event,
                Some(v1::read_terminal_diff_response::Event::File(_))
            );
            metadata
                .push(v1::terminal_page_batch_entry::Content::Summary(summary))
                .await?;
            if is_file {
                send_layout(&mut metadata, &source.manifest().layouts()[file]).await?;
                file += 1;
            }
        }
        metadata.flush().await
    };
    let produce = async {
        let result = super::send_snapshot(&summary_sender, source.manifest().summary()).await;
        drop(summary_sender);
        result
    };
    tokio::try_join!(produce, consume)?;
    Ok(())
}

async fn send_rows(
    sender: &Sender,
    sequence: u64,
    window: RowWindow,
    rows: Vec<Row>,
) -> Result<(), Status> {
    let mut batch = v1::TerminalPageRows {
        file: encode_index(window.file())?,
        start: encode_index(window.start())?,
        rows: Vec::new(),
    };
    let mut bytes = 64;
    for row in rows {
        let row = gtl_wire::proto::terminal_diff::encode_row(&row)
            .map_err(|error| unexpected(error, "encode terminal page"))?;
        let size = row.encoded_len() + 8;
        if !batch.rows.is_empty() && bytes + size > MESSAGE_BYTES_MAX {
            let next = v1::TerminalPageRows {
                file: batch.file,
                start: batch.start + encode_index(batch.rows.len())?,
                rows: Vec::new(),
            };
            send(
                sender,
                sequence,
                Event::Rows(std::mem::replace(&mut batch, next)),
            )
            .await?;
            bytes = 64;
        }
        bytes += size;
        batch.rows.push(row);
    }
    if !batch.rows.is_empty() {
        send(sender, sequence, Event::Rows(batch)).await?;
    }
    Ok(())
}

async fn send_layout(
    metadata: &mut Batch<'_>,
    layout: &gtl_wire::terminal_diff::pages::FileLayout,
) -> Result<(), Status> {
    let chunks = layout.hunks().len().div_ceil(8192).max(1);
    for chunk in 0..chunks {
        let start = chunk * 8192;
        let end = (start + 8192).min(layout.hunks().len());
        metadata
            .push(v1::terminal_page_batch_entry::Content::Layout(
                v1::TerminalFileLayout {
                    rows: encode_index(layout.rows())?,
                    hunks: layout.hunks()[start..end]
                        .iter()
                        .copied()
                        .map(encode_index)
                        .collect::<Result<_, _>>()?,
                    line_number_max: layout.line_number_max(),
                    finished: chunk + 1 == chunks,
                },
            ))
            .await?;
    }
    Ok(())
}

struct Batch<'a> {
    sender: &'a Sender,
    sequence: u64,
    entries: Vec<v1::TerminalPageBatchEntry>,
    bytes: usize,
}

impl<'a> Batch<'a> {
    fn new(sender: &'a Sender, sequence: u64) -> Self {
        Self {
            sender,
            sequence,
            entries: Vec::new(),
            bytes: 0,
        }
    }

    async fn push(
        &mut self,
        content: v1::terminal_page_batch_entry::Content,
    ) -> Result<(), Status> {
        let entry = v1::TerminalPageBatchEntry {
            content: Some(content),
        };
        let bytes = entry.encoded_len() + 8;
        if bytes + 64 > MESSAGE_BYTES_MAX {
            return Err(status(&ViewerFailure::ResponseTooLarge));
        }
        if self.bytes + bytes + 64 > MESSAGE_BYTES_MAX
            || self.entries.len() == gtl_wire::terminal_diff::pages::BATCH_ENTRIES_MAX
        {
            self.flush().await?;
        }
        self.bytes += bytes;
        self.entries.push(entry);
        Ok(())
    }

    async fn flush(&mut self) -> Result<(), Status> {
        if self.entries.is_empty() {
            return Ok(());
        }
        send(
            self.sender,
            self.sequence,
            Event::Batch(v1::TerminalPageBatch {
                entries: std::mem::take(&mut self.entries),
            }),
        )
        .await?;
        self.bytes = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn blocking_work_keeps_its_permits_until_it_returns_after_its_session_ended()
    -> Result<(), Box<dyn std::error::Error>> {
        let workers = Arc::new(Semaphore::new(1));
        let readers = Arc::new(Semaphore::new(1));
        let session = SessionWork {
            workers: workers.clone(),
            reader: Arc::new(readers.clone().acquire_owned().await?),
            read_deadline: Duration::from_millis(50),
        };
        let (finish, finished) = std::sync::mpsc::channel::<()>();

        let timed_out = work(&session, move || {
            let _ = finished.recv_timeout(Duration::from_secs(30));
            Ok(())
        })
        .await;
        drop(session);

        assert_eq!(
            timed_out
                .err()
                .as_ref()
                .and_then(crate::services::status::decoded_failure),
            Some(Failure::Unavailable)
        );
        assert_eq!(workers.available_permits(), 0);
        assert_eq!(readers.available_permits(), 0);

        finish.send(())?;
        let (_worker, _reader) = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(workers.acquire(), readers.acquire())
        })
        .await?;
        Ok(())
    }
}
