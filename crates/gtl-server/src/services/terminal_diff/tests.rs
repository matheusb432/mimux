//! A read's Git processes stop at its deadline or when its client leaves, and only then does it
//! release its permits.

use std::{error::Error, path::Path, time::Duration};

use gtl_infra::{testing::TestRepository, user_config::TomlSettingsStore};
use gtl_models::failure::{Failure, ViewerFailure};
use gtl_wire::{
    proto::terminal_diff::SnapshotDecoder,
    terminal_diff::TerminalDiff,
    v1::{
        self, read_terminal_pages_request, read_terminal_pages_response, terminal_changes::Shown,
        terminal_diff_service_client::TerminalDiffServiceClient,
        terminal_diff_service_server::TerminalDiffServiceServer,
    },
};
use mimux_local_transport::{LocalEndpoint, LocalListener};
use tokio::{sync::mpsc, task::JoinHandle};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{
    Request, Status, Streaming,
    transport::{Channel, Server},
};

use super::TerminalDiffGrpcService;
use crate::{
    services::status::{decoded_failure, status},
    state::AppState,
};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

/// A failing fix must not hang the suite: everything a test waits for has this bound.
const TEST_BOUND: Duration = Duration::from_secs(90);

/// One service served over its own socket; several can share one set of permits.
struct ServedService {
    channel: Channel,
    task: JoinHandle<()>,
    _root: tempfile::TempDir,
}

impl ServedService {
    async fn start(service: TerminalDiffGrpcService) -> TestResult<Self> {
        let root = tempfile::tempdir()?;
        let endpoint = LocalEndpoint::from_root(root.path().join("runtime"))?;
        let listener = LocalListener::bind(&endpoint, Duration::from_secs(1)).await?;
        let task = tokio::spawn(async move {
            let (incoming, _ownership) = listener.into_parts();
            let server = TerminalDiffServiceServer::new(service)
                .max_encoding_message_size(gtl_wire::terminal_diff::MESSAGE_BYTES_MAX);
            let _ = Server::builder()
                .add_service(server)
                .serve_with_incoming(incoming)
                .await;
        });
        let channel = endpoint.connect(Duration::from_secs(5), TEST_BOUND).await?;
        Ok(Self {
            channel,
            task,
            _root: root,
        })
    }

    fn client(&self) -> TerminalDiffServiceClient<Channel> {
        TerminalDiffServiceClient::new(self.channel.clone())
            .max_decoding_message_size(gtl_wire::terminal_diff::MESSAGE_BYTES_MAX)
    }
}

impl Drop for ServedService {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn state(data: &Path) -> TestResult<AppState> {
    Ok(AppState::open(
        gtl_infra::app_state::SqliteAppState::open_for_test(data).await?,
        data,
        TomlSettingsStore::new(None),
        crate::GitBoxSync {
            peers: crate::GitPeers::default(),
            box_sync_default: false,
            periodic_fetch: true,
            peer_checkouts: std::sync::Arc::new(gtl_infra::testing::LocalPeerCheckouts::default()),
        },
    )?)
}

async fn read_snapshot(
    client: &mut TerminalDiffServiceClient<Channel>,
    request: v1::ReadTerminalDiffRequest,
) -> Result<TerminalDiff, Box<dyn Error>> {
    let mut stream = client.read_terminal_diff(request).await?.into_inner();
    let mut decoder = SnapshotDecoder::default();
    while let Some(event) = stream.message().await? {
        decoder.accept(event)?;
    }
    Ok(decoder.finish()?)
}

/// An open page session: dropping it closes the client's request and response streams.
struct PageSession {
    _requests: mpsc::Sender<v1::ReadTerminalPagesRequest>,
    responses: Streaming<v1::ReadTerminalPagesResponse>,
}

impl PageSession {
    async fn open(
        client: &mut TerminalDiffServiceClient<Channel>,
        comparison: v1::ReadTerminalDiffRequest,
    ) -> Result<Self, Status> {
        let (requests, receiver) = mpsc::channel(1);
        requests
            .send(v1::ReadTerminalPagesRequest {
                sequence: 0,
                request: Some(read_terminal_pages_request::Request::Open(
                    v1::TerminalPagesOpen {
                        comparison: Some(comparison),
                        full_context: true,
                        changes_first: false,
                        anchor: None,
                    },
                )),
            })
            .await
            .map_err(|_| status(&Failure::Unavailable))?;
        let responses = client
            .read_terminal_pages(Request::new(ReceiverStream::new(receiver)))
            .await?
            .into_inner();
        Ok(Self {
            _requests: requests,
            responses,
        })
    }

    /// Reads the opening response and counts the files in its manifest.
    async fn finish_opening(&mut self) -> Result<usize, Status> {
        let mut files = 0;
        while let Some(response) = self.responses.message().await? {
            match response.event {
                Some(read_terminal_pages_response::Event::Completed(_)) => return Ok(files),
                Some(read_terminal_pages_response::Event::Batch(batch)) => {
                    files += batch_files(&batch);
                }
                _ => {}
            }
        }
        Err(status(&Failure::Unavailable))
    }
}

fn batch_files(batch: &v1::TerminalPageBatch) -> usize {
    batch
        .entries
        .iter()
        .filter(|entry| {
            let Some(v1::terminal_page_batch_entry::Content::Summary(summary)) = &entry.content
            else {
                return false;
            };
            matches!(
                summary.event,
                Some(v1::read_terminal_diff_response::Event::File(_))
            )
        })
        .count()
}

#[cfg(target_os = "linux")]
mod hung_git;

/// The comparison's own diff is captured in full and discarded when one commit is shown, so its
/// raw output has no snapshot budget: it can pass the overview's output cap in a read that works.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_keeps_working_past_64_mib_of_git_output_and_oversize_stays_too_large() -> TestResult
{
    const BIG_FILE_LINES: usize = 66 * 1024;
    tokio::time::timeout(TEST_BOUND, async {
        let data = tempfile::tempdir()?;
        let state = state(data.path()).await?;
        let served = ServedService::start(TerminalDiffGrpcService::new(state)).await?;
        let repository = TestRepository::new();
        repository.write("base.txt", "base\n");
        repository.commit_all("Base");
        let mut line = "x".repeat(1023);
        line.push('\n');
        repository.write("big.txt", line.repeat(BIG_FILE_LINES));
        repository.commit_all("Add big");
        repository.write("small.txt", "small\n");
        let small = repository.commit_all("Add small");
        let request = |changes| v1::ReadTerminalDiffRequest {
            working_directory: repository.path().to_string_lossy().into_owned(),
            target: Some(v1::DiffTarget {
                selection: Some(v1::diff_target::Selection::LastCommitCount(2)),
            }),
            text: None,
            changes,
        };
        let showing_small = request(Some(v1::TerminalChanges {
            shown: Some(Shown::Commit(small.clone())),
        }));

        let mut client = served.client();
        let snapshot = read_snapshot(&mut client, showing_small.clone()).await?;
        assert_eq!(
            snapshot
                .files()
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            ["small.txt"]
        );
        let mut session = PageSession::open(&mut client, showing_small).await?;
        assert_eq!(session.finish_opening().await?, 1);
        drop(session);

        let oversize = client
            .read_terminal_diff(request(None))
            .await?
            .into_inner()
            .message()
            .await
            .err()
            .ok_or("the whole comparison exceeds the snapshot limit")?;
        assert_eq!(
            decoded_failure(&oversize),
            Some(ViewerFailure::RangeTooLarge.into())
        );
        TestResult::Ok(())
    })
    .await?
}
