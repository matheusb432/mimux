//! Server lifecycle adapter for application-owned terminal quick reads.

use std::sync::Arc;

use mimux_application::{
    ports::TerminalWorkingDirectory,
    terminal::quick_read::{
        TerminalQuickReadCandidate, TerminalQuickReadSessionState, TerminalQuickReadSessions,
        TerminalQuickReadUpdates,
        record_terminal_quick_read::{self, RecordTerminalQuickRead},
    },
};
use mimux_infra::fs::LocalFileSystem;
use mimux_models::{RecentFiles, SessionName};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(crate) const CANDIDATE_QUEUE_DEPTH: usize = 32;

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
    pub(crate) candidates: mpsc::Sender<TerminalQuickReadCandidate>,
    pub(crate) handle: tokio::task::JoinHandle<()>,
}

fn spawn_detection_worker(
    working_directory: Arc<dyn TerminalWorkingDirectory>,
    file_system: LocalFileSystem,
    session: TerminalQuickReadSessionState,
    cancellation: CancellationToken,
) -> DetectionWorker {
    let (candidates, candidate_receiver) =
        mpsc::channel::<TerminalQuickReadCandidate>(CANDIDATE_QUEUE_DEPTH);
    let handle = tokio::spawn(run_detection_worker(
        working_directory,
        file_system,
        session,
        cancellation,
        candidate_receiver,
    ));
    DetectionWorker { candidates, handle }
}

async fn run_detection_worker(
    working_directory: Arc<dyn TerminalWorkingDirectory>,
    file_system: LocalFileSystem,
    mut session: TerminalQuickReadSessionState,
    cancellation: CancellationToken,
    mut candidates: mpsc::Receiver<TerminalQuickReadCandidate>,
) {
    while let Some(candidate) = receive_candidate(&mut candidates, &cancellation).await {
        match record_candidate(candidate, &working_directory, file_system, session).await {
            Ok(next_session) => session = next_session,
            Err(error) => {
                eprintln!("mimux-server: terminal file detection worker failed: {error}");
                return;
            }
        }
    }
}

async fn receive_candidate(
    candidates: &mut mpsc::Receiver<TerminalQuickReadCandidate>,
    cancellation: &CancellationToken,
) -> Option<TerminalQuickReadCandidate> {
    tokio::select! {
        () = cancellation.cancelled() => None,
        candidate = candidates.recv() => candidate,
    }
}

async fn record_candidate(
    candidate: TerminalQuickReadCandidate,
    working_directory: &Arc<dyn TerminalWorkingDirectory>,
    file_system: LocalFileSystem,
    mut session: TerminalQuickReadSessionState,
) -> Result<TerminalQuickReadSessionState, tokio::task::JoinError> {
    let working_directory = Arc::clone(working_directory);
    tokio::task::spawn_blocking(move || {
        let _ = record_terminal_quick_read::execute(
            RecordTerminalQuickRead { candidate },
            &mut session,
            working_directory.as_ref(),
            &file_system,
        );
        session
    })
    .await
}
