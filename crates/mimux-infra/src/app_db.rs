use std::{
    sync::{Arc, Weak},
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::app_db::{AppDb, AppDbReadTransaction, AppDbTransaction};
use mimux_replica_application::ports::{ReplicaConnection, ReplicaDb, ReplicaTransaction};
use mimux_replica_infra::SqliteReplicaStore;
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};
use tokio::{
    sync::{Mutex, OwnedMutexGuard, mpsc, oneshot},
    task::JoinHandle,
};

use crate::{
    agent_threads::agent_thread_store::SqliteAgentThreadStore,
    profile_terminal_tabs::project_terminal_tab_store::SqliteTerminalTabStore,
    profiles::profile_project_store::SqliteProfileStore,
    projects::{project_cache::ProjectCache, project_store::SqliteProjectStore},
    terminal_layouts::terminal_layout_store::SqliteTerminalLayoutStore,
};

const DATABASE_WAIT_MAX: Duration = Duration::from_secs(5);

struct CommitRequest {
    transaction: Transaction<'static, Sqlite>,
    writer: OwnedMutexGuard<()>,
    projects_changed: bool,
    reply: oneshot::Sender<anyhow::Result<()>>,
}

enum WorkerRequest {
    Commit(CommitRequest),
    Stop,
}

pub(crate) struct AppDbState {
    pub(crate) pool: SqlitePool,
    // An owned guard keeps write admission locked after a caller hands off its commit.
    pub(crate) writer: Arc<Mutex<()>>,
    pub(crate) project_cache: ProjectCache,
    sender: mpsc::Sender<WorkerRequest>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for AppDbState {
    fn drop(&mut self) {
        if let Some(task) = self.task.get_mut().take() {
            task.abort();
        }
    }
}

/// Share one instance per database. Direct runtime SQL that changes cached data is unsupported.
#[derive(Clone)]
pub struct SqliteAppDb {
    pub(crate) state: Arc<AppDbState>,
}

impl SqliteAppDb {
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        // The writer gate permits only one outstanding commit request.
        let (sender, receiver) = mpsc::channel(1);
        let state = Arc::new_cyclic(|weak| AppDbState {
            pool,
            writer: Arc::new(Mutex::new(())),
            project_cache: ProjectCache::default(),
            sender,
            // The idle worker must not keep its own sender and database alive.
            task: Mutex::new(Some(tokio::spawn(run_worker(weak.clone(), receiver)))),
        });
        Self { state }
    }

    /// Call after stopping request admission and draining interactors.
    pub async fn shutdown(&self) -> anyhow::Result<()> {
        let mut task = self.state.task.lock().await;
        let Some(worker) = task.as_mut() else {
            return Ok(());
        };
        let result = tokio::time::timeout(DATABASE_WAIT_MAX, async {
            let _ = self.state.sender.send(WorkerRequest::Stop).await;
            (&mut *worker)
                .await
                .context("joining database completion worker")
        })
        .await;
        if let Ok(result) = result {
            task.take();
            result
        } else {
            worker.abort();
            let _ = worker.await;
            task.take();
            anyhow::bail!("database completion worker shutdown timed out");
        }
    }
}

impl AppDb for SqliteAppDb {
    type Transaction = SqliteAppDbTransaction;
    type ReadTransaction = SqliteAppDbRead;
    type Projects = SqliteProjectStore;
    type Profiles = SqliteProfileStore;
    type TerminalTabs = SqliteTerminalTabStore;
    type TerminalLayouts = SqliteTerminalLayoutStore;
    type AgentThreads = SqliteAgentThreadStore;
    type Workspace = crate::workspace::store::SqliteWorkspaceStore;

    async fn begin_write(&self) -> anyhow::Result<Self::Transaction> {
        let writer = tokio::time::timeout(
            DATABASE_WAIT_MAX,
            Arc::clone(&self.state.writer).lock_owned(),
        )
        .await
        .context("waiting for database writer")?;
        let transaction = self
            .state
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .context("starting database write transaction")?;
        Ok(SqliteAppDbTransaction {
            transaction,
            writer,
            state: Arc::clone(&self.state),
            projects_changed: false,
        })
    }

    async fn begin_read(&self) -> anyhow::Result<Self::ReadTransaction> {
        let transaction = self
            .state
            .pool
            .begin()
            .await
            .context("starting a database read")?;
        Ok(SqliteAppDbRead { transaction })
    }

    fn projects(&self) -> Self::Projects {
        SqliteProjectStore
    }
    fn profiles(&self) -> Self::Profiles {
        SqliteProfileStore
    }
    fn terminal_tabs(&self) -> Self::TerminalTabs {
        SqliteTerminalTabStore
    }
    fn terminal_layouts(&self) -> Self::TerminalLayouts {
        SqliteTerminalLayoutStore
    }
    fn agent_threads(&self) -> Self::AgentThreads {
        SqliteAgentThreadStore
    }
    fn workspace(&self) -> Self::Workspace {
        crate::workspace::store::SqliteWorkspaceStore
    }
}

pub struct SqliteAppDbTransaction {
    transaction: Transaction<'static, Sqlite>,
    writer: OwnedMutexGuard<()>,
    pub(crate) state: Arc<AppDbState>,
    pub(crate) projects_changed: bool,
}

impl SqliteAppDbTransaction {
    pub(crate) fn connection(&mut self) -> &mut SqliteConnection {
        &mut self.transaction
    }

    /// The transaction's connection, through which a module the server hosts writes its own
    /// tables in the same commit as core's.
    pub fn module_connection(&mut self) -> &mut SqliteConnection {
        &mut self.transaction
    }
}

impl AppDbTransaction for SqliteAppDbTransaction {
    async fn commit(self) -> anyhow::Result<()> {
        let Self {
            transaction,
            writer,
            state,
            projects_changed,
        } = self;
        let (reply, result) = oneshot::channel();
        state
            .sender
            .send(WorkerRequest::Commit(CommitRequest {
                transaction,
                writer,
                projects_changed,
                reply,
            }))
            .await
            .map_err(|_| anyhow::anyhow!("database completion worker stopped"))?;
        result
            .await
            .context("waiting for database commit completion")?
    }

    async fn rollback(self) -> anyhow::Result<()> {
        self.transaction
            .rollback()
            .await
            .context("rolling back database transaction")
    }

    async fn savepoint(&mut self) -> anyhow::Result<()> {
        sqlx::query("SAVEPOINT application_step")
            .execute(&mut *self.transaction)
            .await
            .context("marking a savepoint")?;
        Ok(())
    }

    async fn release_savepoint(&mut self) -> anyhow::Result<()> {
        sqlx::query("RELEASE application_step")
            .execute(&mut *self.transaction)
            .await
            .context("releasing a savepoint")?;
        Ok(())
    }

    async fn rollback_to_savepoint(&mut self) -> anyhow::Result<()> {
        sqlx::query("ROLLBACK TO application_step")
            .execute(&mut *self.transaction)
            .await
            .context("returning to a savepoint")?;
        sqlx::query("RELEASE application_step")
            .execute(&mut *self.transaction)
            .await
            .context("releasing a returned savepoint")?;
        Ok(())
    }
}

/// A deferred transaction: in WAL mode its first statement fixes the state the rest read.
pub struct SqliteAppDbRead {
    transaction: Transaction<'static, Sqlite>,
}

impl SqliteAppDbRead {
    pub(crate) fn connection(&mut self) -> &mut SqliteConnection {
        &mut self.transaction
    }
}

impl AppDbReadTransaction for SqliteAppDbRead {
    async fn end(self) -> anyhow::Result<()> {
        self.transaction
            .rollback()
            .await
            .context("ending a database read")
    }
}

impl ReplicaConnection for SqliteAppDbTransaction {
    fn sqlite(&mut self) -> &mut SqliteConnection {
        self.connection()
    }
}

impl ReplicaTransaction for SqliteAppDbTransaction {
    async fn commit(self) -> anyhow::Result<()> {
        AppDbTransaction::commit(self).await
    }

    async fn rollback(self) -> anyhow::Result<()> {
        AppDbTransaction::rollback(self).await
    }

    async fn savepoint(&mut self) -> anyhow::Result<()> {
        AppDbTransaction::savepoint(self).await
    }

    async fn release_savepoint(&mut self) -> anyhow::Result<()> {
        AppDbTransaction::release_savepoint(self).await
    }

    async fn rollback_to_savepoint(&mut self) -> anyhow::Result<()> {
        AppDbTransaction::rollback_to_savepoint(self).await
    }
}

/// The replica layer writes through the same transactions as every other write, so its pages
/// keep the shared caches coherent; its reads see one state of the database without waiting for
/// the writer.
impl ReplicaDb for SqliteAppDb {
    type Transaction = SqliteAppDbTransaction;
    type ReadTransaction = Transaction<'static, Sqlite>;
    type Store = SqliteReplicaStore;

    async fn begin_write(&self) -> anyhow::Result<Self::Transaction> {
        AppDb::begin_write(self).await
    }

    async fn begin_read(&self) -> anyhow::Result<Self::ReadTransaction> {
        self.state
            .pool
            .begin()
            .await
            .context("starting a database read")
    }

    fn replica_store(&self) -> Self::Store {
        SqliteReplicaStore
    }
}

async fn run_worker(state: Weak<AppDbState>, mut requests: mpsc::Receiver<WorkerRequest>) {
    let mut refresh_projects = false;
    loop {
        let request = if refresh_projects {
            let Some(state) = state.upgrade() else {
                break;
            };
            // Feature refresh never holds up an accepted commit.
            tokio::select! {
                biased;
                request = requests.recv() => request,
                result = state.project_cache.refresh(&state.pool, &state.writer) => {
                    if let Err(error) = result { tracing::warn!(%error, "refreshing project cache failed"); }
                    refresh_projects = false;
                    continue;
                }
            }
        } else {
            requests.recv().await
        };
        match request {
            Some(WorkerRequest::Commit(request)) => {
                let result = request
                    .transaction
                    .commit()
                    .await
                    .context("committing database mutation");
                drop(request.writer);
                refresh_projects |= request.projects_changed;
                let _ = request.reply.send(result);
            }
            Some(WorkerRequest::Stop) | None => break,
        }
    }
}
