use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gtl_application::diffs::{
    read_terminal_diff::{self, ReadTerminalDiff},
    read_terminal_overview::{self, ReadTerminalOverview},
};
use gtl_models::{
    diffs::DiffTextId,
    failure::{Failure, ViewerFailure},
    paths::ProjectName,
};
use gtl_wire::{
    proto::terminal_diff::{
        decode_changes, encode_changes, encode_commit, encode_row, overview::encode_overview,
    },
    terminal_diff::{BATCH_COMMITS_MAX, BATCH_ROWS_MAX, MESSAGE_BYTES_MAX, Row, TerminalDiff},
    v1::{
        self, read_terminal_diff_response::Event, terminal_diff_service_server::TerminalDiffService,
    },
};
use prost::Message as _;
use tokio::sync::{Semaphore, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

use super::{
    status::{GrpcResultExt as _, invalid_request, status},
    unexpected,
};
use crate::state::AppState;

mod pages;
#[cfg(test)]
mod tests;

/// Overview reads run Git processes; more queue for a permit within the read deadline.
const OVERVIEW_READERS_MAX: usize = 4;
const READ_DEADLINE: Duration = Duration::from_secs(120);

pub(crate) struct TerminalDiffGrpcService {
    state: AppState,
    workers: Arc<Semaphore>,
    readers: Arc<Semaphore>,
    overview_readers: Arc<Semaphore>,
    read_deadline: Duration,
}

impl TerminalDiffGrpcService {
    pub(crate) fn new(state: AppState) -> Self {
        Self {
            state,
            workers: Arc::new(Semaphore::new(2)),
            readers: Arc::new(Semaphore::new(
                gtl_wire::terminal_diff::pages::SESSION_COUNT_MAX,
            )),
            overview_readers: Arc::new(Semaphore::new(OVERVIEW_READERS_MAX)),
            read_deadline: READ_DEADLINE,
        }
    }
}

#[tonic::async_trait]
impl TerminalDiffService for TerminalDiffGrpcService {
    type ReadTerminalPagesStream = ReceiverStream<Result<v1::ReadTerminalPagesResponse, Status>>;

    async fn read_terminal_pages(
        &self,
        request: Request<tonic::Streaming<v1::ReadTerminalPagesRequest>>,
    ) -> Result<Response<Self::ReadTerminalPagesStream>, Status> {
        pages::read(self, request.into_inner())
    }

    async fn read_terminal_overview(
        &self,
        request: Request<v1::ReadTerminalOverviewRequest>,
    ) -> Result<Response<v1::ReadTerminalOverviewResponse>, Status> {
        gtl_stage_trace::mark!("overview.rpc.start");
        let request = request.into_inner();
        let request = ReadTerminalOverview {
            cwd: super::absolute_path(request.working_directory, "working_directory")?,
            target: super::diff::validated_diff_target(request.target)?,
        };
        let state = self.state.clone();
        let readers = self.overview_readers.clone();
        // Git processes still running at the deadline are killed, so the read releases its permit.
        let deadline = std::time::Instant::now() + READ_DEADLINE;
        let operation = async move {
            let permit = readers
                .acquire_owned()
                .await
                .map_err(|_| status(&Failure::Unavailable))?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                gtl_infra::git_client::with_deadline(deadline, || {
                    read_terminal_overview::execute(&request, &state.git, &state.database)
                })
                .into_grpc()
            })
            .await
            .map_err(|error| unexpected(error, "read terminal overview"))?
        };
        let overview = tokio::time::timeout(READ_DEADLINE, operation)
            .await
            .map_err(|_| status(&Failure::Unavailable))??;
        let response = encode_overview(&overview);
        gtl_stage_trace::mark!("overview.rpc.encoded");
        Ok(Response::new(response))
    }

    type ReadTerminalDiffStream = ReceiverStream<Result<v1::ReadTerminalDiffResponse, Status>>;

    async fn read_terminal_diff(
        &self,
        request: Request<v1::ReadTerminalDiffRequest>,
    ) -> Result<Response<Self::ReadTerminalDiffStream>, Status> {
        let request = read_request(request.into_inner())?;
        let permit = self
            .workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| status(&Failure::Busy))?;
        let state = self.state.clone();
        let read_deadline = self.read_deadline;
        let deadline = Instant::now() + read_deadline;
        let (sender, receiver) = mpsc::channel(2);
        tokio::spawn(async move {
            let operation = async {
                let (snapshot, _permit) = run_git_read(deadline, "read terminal diff", move || {
                    read_terminal_diff::execute(
                        &request,
                        &state.git,
                        &state.database,
                        &state.database,
                    )
                    .into_grpc()
                    .map(|snapshot| (snapshot, permit))
                })
                .await?;
                send_snapshot(&sender, &snapshot).await
            };
            tokio::select! {
                () = sender.closed() => {},
                result = tokio::time::timeout(read_deadline, operation) => {
                    let result = result.unwrap_or_else(|_| Err(status(&Failure::Unavailable)));
                    if let Err(error) = result { let _ = tokio::time::timeout(Duration::from_secs(1), sender.send(Err(error))).await; }
                }
            }
        });
        Ok(Response::new(ReceiverStream::new(receiver)))
    }
}

/// Cancels when dropped, so every way a read's future ends stops its Git processes.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Runs blocking read work whose Git processes are killed at `deadline` or when this future is
/// dropped. Anything `work` owns, such as its permits, stays held until it has really returned.
async fn run_git_read<T: Send + 'static>(
    deadline: Instant,
    operation: &'static str,
    work: impl FnOnce() -> Result<T, Status> + Send + 'static,
) -> Result<T, Status> {
    let cancellation = Arc::new(AtomicBool::new(false));
    let _cancel_on_drop = CancelOnDrop(cancellation.clone());
    tokio::task::spawn_blocking(move || {
        let result = gtl_infra::git_client::with_read_deadline(deadline, cancellation, work);
        // The kill can beat the caller's timer and surface as the interrupted step's own error.
        if Instant::now() >= deadline {
            return Err(status(&Failure::Unavailable));
        }
        result
    })
    .await
    .map_err(|error| unexpected(error, operation))?
}

fn read_request(request: v1::ReadTerminalDiffRequest) -> Result<ReadTerminalDiff, Status> {
    let Some(text) = request.text else {
        return Ok(ReadTerminalDiff::Repository {
            cwd: super::absolute_path(request.working_directory, "working_directory")?,
            target: super::diff::validated_diff_target(request.target)?,
            changes: decode_changes(request.changes).map_err(|_| invalid_request("changes"))?,
        });
    };
    if !request.working_directory.is_empty()
        || request.target.is_some()
        || request.changes.is_some()
    {
        return Err(invalid_request("text"));
    }
    Ok(ReadTerminalDiff::Text {
        id: DiffTextId::try_new(text.text_id).map_err(|_| invalid_request("text.text_id"))?,
        label: ProjectName::try_new(text.label).map_err(|_| invalid_request("text.label"))?,
    })
}

async fn send(
    sender: &mpsc::Sender<Result<v1::ReadTerminalDiffResponse, Status>>,
    event: Event,
) -> Result<(), Status> {
    let response = v1::ReadTerminalDiffResponse { event: Some(event) };
    if response.encoded_len() > MESSAGE_BYTES_MAX {
        return Err(status(&ViewerFailure::ResponseTooLarge));
    }
    sender
        .send(Ok(response))
        .await
        .map_err(|_| status(&Failure::Unavailable))
}

async fn send_snapshot(
    sender: &mpsc::Sender<Result<v1::ReadTerminalDiffResponse, Status>>,
    snapshot: &TerminalDiff,
) -> Result<(), Status> {
    send(
        sender,
        Event::Header(v1::TerminalDiffHeader {
            title: snapshot.title().to_owned(),
            notes: snapshot.notes().to_vec(),
            checkout: snapshot
                .checkout()
                .map(gtl_wire::proto::terminal_diff::encode_checkout),
            changes: encode_changes(snapshot.commits().shown()),
        }),
    )
    .await?;
    send_commits(sender, snapshot).await?;
    for file in snapshot.files() {
        send(
            sender,
            Event::File(v1::TerminalDiffFile {
                path: file.path.clone(),
                status: gtl_wire::proto::viewer::encode_file_status(file.status),
                added: file.added,
                removed: file.removed,
            }),
        )
        .await?;
        send_rows(sender, &file.compact, false).await?;
        send_rows(sender, &file.full, true).await?;
    }
    send(sender, Event::Completed(v1::Empty {})).await
}

async fn send_commits(
    sender: &mpsc::Sender<Result<v1::ReadTerminalDiffResponse, Status>>,
    snapshot: &TerminalDiff,
) -> Result<(), Status> {
    let mut batch = Vec::new();
    let mut bytes = 32;
    for commit in snapshot.commits().list() {
        let commit = encode_commit(commit);
        let size = commit.encoded_len() + 8;
        if !batch.is_empty()
            && (batch.len() == BATCH_COMMITS_MAX || bytes + size > MESSAGE_BYTES_MAX)
        {
            send(
                sender,
                Event::Commits(v1::TerminalDiffCommits {
                    commits: std::mem::take(&mut batch),
                }),
            )
            .await?;
            bytes = 32;
        }
        bytes += size;
        batch.push(commit);
    }
    if !batch.is_empty() {
        send(
            sender,
            Event::Commits(v1::TerminalDiffCommits { commits: batch }),
        )
        .await?;
    }
    Ok(())
}

async fn send_rows(
    sender: &mpsc::Sender<Result<v1::ReadTerminalDiffResponse, Status>>,
    rows: &[Row],
    full_context: bool,
) -> Result<(), Status> {
    let mut batch = v1::TerminalDiffRows {
        full_context,
        rows: Vec::new(),
    };
    let mut bytes = 32;
    for row in rows {
        let row = encode_row(row).map_err(|error| unexpected(error, "encode terminal row"))?;
        let size = row.encoded_len() + 8;
        if !batch.rows.is_empty()
            && (batch.rows.len() == BATCH_ROWS_MAX || bytes + size > MESSAGE_BYTES_MAX)
        {
            send(
                sender,
                Event::Rows(std::mem::replace(
                    &mut batch,
                    v1::TerminalDiffRows {
                        full_context,
                        rows: Vec::new(),
                    },
                )),
            )
            .await?;
            bytes = 32;
        }
        bytes += size;
        batch.rows.push(row);
    }
    if !batch.rows.is_empty() {
        send(sender, Event::Rows(batch)).await?;
    }
    Ok(())
}
