//! The transcript index: a worker that catches it up after startup and whenever a transcript
//! query asks, and the index the queries answer from.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use mimux_application::agents::{
    catch_up_agent_transcripts::{self, CatchUpAgentTranscripts, CaughtUpAgentTranscripts},
    transcript_files::TranscriptHomeSources,
};
use mimux_infra::agent_transcripts::{LocalTranscriptFiles, SqliteTranscriptIndex};
use mimux_models::{agents::transcripts::TranscriptBacklog, claude_usage::ClaudeAccount};
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

/// Bounds one pass, so a query waiting on the next pass and shutdown both wait at most about
/// this long for the one running.
const PASS_DURATION_MAX: Duration = Duration::from_secs(1);
const PASS_BYTES_MAX: u64 = 256 * 1024 * 1024;
/// How long a query waits for a pass that starts after it before answering from the index.
const QUERY_CATCH_UP_WAIT_MAX: Duration = Duration::from_millis(2_500);
/// The pause between passes while files remain unread, which keeps the first build of a large
/// index from monopolizing the disk and a blocking thread.
const PASS_PAUSE_WHILE_BEHIND: Duration = Duration::from_millis(100);
/// Bounds the pause before retrying a pass that failed, which doubles with each failure in a
/// row from the minimum.
const PASS_RETRY_DELAY_MIN: Duration = Duration::from_secs(1);
const PASS_RETRY_DELAY_MAX: Duration = Duration::from_secs(60);

/// What the worker waits for before its next pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NextPass {
    /// Files remain unread: a short pause.
    WhileBehind,
    /// The pass failed: a pause that grows with each failure in a row.
    Retry(Duration),
    /// The index is caught up: a query's request.
    OnRequest,
}

fn pass_retry_delay(failures_in_row: u32) -> Duration {
    let doublings = failures_in_row.saturating_sub(1);
    PASS_RETRY_DELAY_MIN
        .saturating_mul(2_u32.saturating_pow(doublings))
        .min(PASS_RETRY_DELAY_MAX)
}

/// What the worker has done and has left.
#[derive(Clone, Copy, Debug, Default)]
struct IndexStatus {
    passes_started: u64,
    passes_finished: u64,
    running: bool,
    files_pending: u64,
    bytes_pending: u64,
}

struct Inner {
    index: SqliteTranscriptIndex,
    homes: TranscriptHomeSources,
    requested: Notify,
    status: watch::Sender<IndexStatus>,
}

/// The transcript index and the worker that keeps it caught up, one pass at a time.
#[derive(Clone)]
pub(crate) struct AgentTranscripts(Arc<Inner>);

impl AgentTranscripts {
    /// Opens the index at `database`, reading the configured accounts' homes, each harness's
    /// default home, and the homes discovered in `home_directory`.
    pub(crate) async fn open(
        database: PathBuf,
        configured: Vec<ClaudeAccount>,
        home_directory: PathBuf,
    ) -> anyhow::Result<Self> {
        let index = SqliteTranscriptIndex::open(&database).await?;
        Ok(Self(Arc::new(Inner {
            index,
            homes: TranscriptHomeSources {
                configured,
                claude_default: mimux_infra::claude_usage::default_claude_home()
                    .map(|home| PathBuf::from(home.as_ref())),
                codex_default: mimux_infra::agent_processes::default_codex_home(),
                home_directory,
            },
            requested: Notify::new(),
            status: watch::Sender::new(IndexStatus {
                running: true,
                ..IndexStatus::default()
            }),
        })))
    }

    pub(crate) fn index(&self) -> &SqliteTranscriptIndex {
        &self.0.index
    }

    /// Asks for a pass and waits, up to [`QUERY_CATCH_UP_WAIT_MAX`], for one that started after
    /// the request to finish; returns what the index has not read by then.
    pub(crate) async fn catch_up(&self) -> TranscriptBacklog {
        let mut status = self.0.status.subscribe();
        let wanted = status.borrow().passes_started + 1;
        self.0.requested.notify_one();
        let _ = tokio::time::timeout(
            QUERY_CATCH_UP_WAIT_MAX,
            status.wait_for(|status| status.passes_finished >= wanted),
        )
        .await;
        let status = *status.borrow();
        TranscriptBacklog {
            files_pending: status.files_pending,
            bytes_pending: status.bytes_pending,
            pass_running: status.running,
        }
    }

    /// Runs passes until `cancellation`: one after another, paced, while files remain unread,
    /// then one per request. Cancellation drops a running pass, whose uncommitted chunk rolls
    /// back, and closes the index.
    pub(crate) async fn run(self, cancellation: CancellationToken) {
        tokio::select! {
            () = cancellation.cancelled() => {}
            () = self.passes() => {}
        }
        self.0.index.close().await;
    }

    /// Publishes what a pass left unread and logs what it could not read; returns what the next
    /// pass waits for.
    fn record(
        &self,
        caught_up: &CaughtUpAgentTranscripts,
        first_build_logged: &mut bool,
    ) -> NextPass {
        for failure in &caught_up.failures {
            tracing::debug!(
                path = %failure.path.display(),
                error = format!("{:#}", failure.error),
                "a transcript could not be read"
            );
        }
        if caught_up.files_pending == 0 && !*first_build_logged {
            *first_build_logged = true;
            tracing::info!(
                unreadable_lines = caught_up.unreadable_lines,
                failed = caught_up.failed,
                "the agent transcript index caught up"
            );
            for failure in &caught_up.failures {
                tracing::warn!(
                    path = %failure.path.display(),
                    error = format!("{:#}", failure.error),
                    "the agent transcript index left out what it could not read"
                );
            }
        }
        self.0.status.send_modify(|status| {
            status.files_pending = caught_up.files_pending;
            status.bytes_pending = caught_up.bytes_pending;
        });
        if caught_up.files_pending > 0 {
            NextPass::WhileBehind
        } else {
            NextPass::OnRequest
        }
    }

    async fn passes(&self) {
        let mut first_build_logged = false;
        let mut failures_in_row: u32 = 0;
        loop {
            self.0.status.send_modify(|status| {
                status.passes_started += 1;
                status.running = true;
            });
            let started = Instant::now();
            let caught_up = catch_up_agent_transcripts::execute(
                CatchUpAgentTranscripts {
                    homes: &self.0.homes,
                    deadline: started + PASS_DURATION_MAX,
                    bytes_max: PASS_BYTES_MAX,
                },
                &LocalTranscriptFiles,
                &self.0.index,
            )
            .await;
            let next = match caught_up {
                Ok(caught_up) => {
                    failures_in_row = 0;
                    self.record(&caught_up, &mut first_build_logged)
                }
                Err(error) => {
                    failures_in_row = failures_in_row.saturating_add(1);
                    tracing::warn!(
                        error = format!("{error:#}"),
                        failures_in_row,
                        "catching up the agent transcript index failed"
                    );
                    NextPass::Retry(pass_retry_delay(failures_in_row))
                }
            };
            self.0.status.send_modify(|status| {
                status.passes_finished += 1;
                status.running = next != NextPass::OnRequest;
            });
            match next {
                NextPass::WhileBehind => tokio::time::sleep(PASS_PAUSE_WHILE_BEHIND).await,
                NextPass::Retry(delay) => tokio::time::sleep(delay).await,
                NextPass::OnRequest => self.0.requested.notified().await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_pass_is_retried_after_a_pause_that_doubles_up_to_its_bound() {
        let delays: Vec<_> = [1, 2, 3, 7, 8, u32::MAX]
            .into_iter()
            .map(pass_retry_delay)
            .collect();
        let seconds = Duration::from_secs;
        assert_eq!(
            delays,
            [
                seconds(1),
                seconds(2),
                seconds(4),
                seconds(60),
                seconds(60),
                seconds(60)
            ]
        );
    }
}
