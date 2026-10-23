//! Server lifecycle adapter for application-owned terminal quick reads.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use mimux_application::{
    ports::TerminalWorkingDirectory,
    terminal::quick_read::{
        TerminalQuickReadSessionState, TerminalQuickReadUpdates,
        get_terminal_quick_read_policy::{self, GetTerminalQuickReadPolicy},
        record_terminal_quick_read::{self, RecordTerminalQuickRead},
    },
};
use mimux_infra::{app_db::SqliteAppDb, fs::LocalFileSystem};
use mimux_models::{RecentFiles, SessionName};
use mimux_wire::terminal::quick_read::{TerminalQuickReadBatch, TerminalQuickReadCandidate};
use tokio::{
    sync::{broadcast, mpsc},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

const DETECTION_BATCH_DELAY: Duration = Duration::from_secs(1);

use crate::state::{AppState, CommittedChange};

struct QuickReadSettings {
    db: SqliteAppDb,
    changes: broadcast::Receiver<CommittedChange>,
}

pub(crate) struct RecentFileBridge {
    file_system: LocalFileSystem,
    session: TerminalQuickReadSessionState,
    pub(crate) updates: TerminalQuickReadUpdates,
    settings: QuickReadSettings,
}

impl RecentFileBridge {
    pub(crate) async fn new(session_name: SessionName, state: &AppState) -> anyhow::Result<Self> {
        let settings = QuickReadSettings {
            db: state.db.clone(),
            changes: state.committed_changes.subscribe(),
        };
        let policy = get_terminal_quick_read_policy::execute(
            GetTerminalQuickReadPolicy {
                session_name: session_name.clone(),
            },
            &settings.db,
        )
        .await?;
        let recent_files = state.recent_file_sessions.clone();
        let updates = recent_files.subscribe(&session_name);
        let mut session = TerminalQuickReadSessionState::new(session_name, recent_files);
        session.configure(policy);
        Ok(Self {
            file_system: state.file_system,
            session,
            updates,
            settings,
        })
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
            self.settings,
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
    settings: QuickReadSettings,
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
        settings,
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
    mut settings: QuickReadSettings,
) {
    let mut deadline = None;
    loop {
        tokio::select! {
            biased;
            () = cancellation.cancelled() => return,
            change = settings.changes.recv() => {
                match change {
                    Ok(CommittedChange::ProjectCatalog) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        match get_terminal_quick_read_policy::execute(
                            GetTerminalQuickReadPolicy { session_name: session.session_name().clone() }, &settings.db,
                        ).await {
                            Ok(policy) => session.configure(policy),
                            Err(error) => tracing::warn!(%error, "refreshing terminal quick-read policy failed"),
                        }
                    }
                    Ok(_) => {},
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
            () = wait_for_batch(deadline) => {
                deadline = None;
                let batch = {
                    let mut pending = pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    std::mem::take(&mut *pending)
                };
                if batch.is_empty() { continue; }
                match record_batch(batch, &working_directory, file_system, session).await {
                    Ok(next_session) => session = next_session,
                    Err(error) => {
                        tracing::warn!(%error, "terminal file detection worker failed");
                        return;
                    }
                }
            }
            ready = candidates.recv() => {
                if ready.is_none() { return; }
                deadline.get_or_insert_with(|| Instant::now() + DETECTION_BATCH_DELAY);
            }
        }
    }
}

async fn wait_for_batch(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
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
