//! Server lifecycle adapter for application-owned terminal quick reads.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use mimux_application::{
    ports::TerminalWorkingDirectory,
    terminal::quick_read::{
        TerminalQuickReadBatch, TerminalQuickReadCandidate, TerminalQuickReadSessionState,
        TerminalQuickReadSessions, TerminalQuickReadUpdates,
        record_terminal_quick_read::{self, RecordTerminalQuickRead},
    },
};
use mimux_infra::fs::LocalFileSystem;
use mimux_models::{RecentFiles, SessionName};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const DETECTION_BATCH_DELAY: Duration = Duration::from_secs(1);

pub(crate) struct RecentFileBridge {
    file_system: LocalFileSystem,
    session: TerminalQuickReadSessionState,
    pub(crate) updates: TerminalQuickReadUpdates,
}

impl RecentFileBridge {
    pub(crate) fn new(
        session_name: SessionName,
        file_system: LocalFileSystem,
        recent_files: TerminalQuickReadSessions,
    ) -> Self {
        let updates = recent_files.subscribe(&session_name);
        Self {
            file_system,
            session: TerminalQuickReadSessionState::new(session_name, recent_files),
            updates,
        }
    }

    pub(crate) fn snapshot(&self) -> RecentFiles {
        self.updates.snapshot()
    }

    pub(crate) fn start_worker(
        self,
        working_directory: Arc<dyn TerminalWorkingDirectory>,
        cancellation: CancellationToken,
    ) -> (DetectionWorker, TerminalQuickReadUpdates) {
        let worker = spawn_detection_worker(
            working_directory,
            self.file_system,
            self.session,
            cancellation,
        );
        (worker, self.updates)
    }
}

pub(crate) struct DetectionWorker {
    pub(crate) candidates: DetectionCandidates,
    pub(crate) handle: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
pub(crate) struct DetectionCandidates {
    pending: Arc<Mutex<TerminalQuickReadBatch>>,
    ready: mpsc::Sender<()>,
}

impl DetectionCandidates {
    pub(crate) fn enqueue(&self, candidates: Vec<TerminalQuickReadCandidate>) {
        if candidates.is_empty() {
            return;
        }
        {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for candidate in candidates {
                pending.push(candidate);
            }
        }
        let _ = self.ready.try_send(());
    }
}

fn spawn_detection_worker(
    working_directory: Arc<dyn TerminalWorkingDirectory>,
    file_system: LocalFileSystem,
    session: TerminalQuickReadSessionState,
    cancellation: CancellationToken,
) -> DetectionWorker {
    let pending = Arc::new(Mutex::new(TerminalQuickReadBatch::default()));
    let (ready, candidate_receiver) = mpsc::channel(1);
    let candidates = DetectionCandidates {
        pending: Arc::clone(&pending),
        ready,
    };
    let handle = tokio::spawn(run_detection_worker(
        working_directory,
        file_system,
        session,
        cancellation,
        candidate_receiver,
        pending,
    ));
    DetectionWorker { candidates, handle }
}

async fn run_detection_worker(
    working_directory: Arc<dyn TerminalWorkingDirectory>,
    file_system: LocalFileSystem,
    mut session: TerminalQuickReadSessionState,
    cancellation: CancellationToken,
    mut candidates: mpsc::Receiver<()>,
    pending: Arc<Mutex<TerminalQuickReadBatch>>,
) {
    while let Some(batch) = receive_batch(&mut candidates, &pending, &cancellation).await {
        if batch.is_empty() {
            continue;
        }
        match record_batch(batch, &working_directory, file_system, session).await {
            Ok(next_session) => session = next_session,
            Err(error) => {
                tracing::warn!(%error, "terminal file detection worker failed");
                return;
            }
        }
    }
}

async fn receive_batch(
    candidates: &mut mpsc::Receiver<()>,
    pending: &Mutex<TerminalQuickReadBatch>,
    cancellation: &CancellationToken,
) -> Option<TerminalQuickReadBatch> {
    tokio::select! {
        () = cancellation.cancelled() => return None,
        ready = candidates.recv() => ready?,
    }
    tokio::select! {
        () = cancellation.cancelled() => return None,
        () = tokio::time::sleep(DETECTION_BATCH_DELAY) => {},
    }
    let _ = candidates.try_recv();
    let mut pending = pending
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Some(std::mem::take(&mut *pending))
}

async fn record_batch(
    candidates: TerminalQuickReadBatch,
    working_directory: &Arc<dyn TerminalWorkingDirectory>,
    file_system: LocalFileSystem,
    mut session: TerminalQuickReadSessionState,
) -> Result<TerminalQuickReadSessionState, tokio::task::JoinError> {
    let working_directory = Arc::clone(working_directory);
    tokio::task::spawn_blocking(move || {
        let _ = record_terminal_quick_read::execute(
            RecordTerminalQuickRead { candidates },
            &mut session,
            working_directory.as_ref(),
            &file_system,
        );
        session
    })
    .await
}
