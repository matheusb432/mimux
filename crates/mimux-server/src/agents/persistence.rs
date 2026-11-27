//! Stores this machine's agent threads behind the registry: each mutation wakes one writer, which
//! drains the registry's changed threads and stores them in one transaction per batch, off the
//! registry's lock. A report that may register a thread the registry does not hold takes it up
//! from the thread's last drained state, or else its stored row.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use mimux_application::agents::{
    agent_thread_store::AgentStoreIdentity,
    get_agent_thread::{self, GetAgentThread},
    save_agent_threads::{self, SaveAgentThreads},
};
use mimux_infra::app_db::SqliteAppDb;
use mimux_models::agents::{
    AGENTS_MAX, AgentHostName, AgentReport, AgentStoreIncarnation, AgentSyncRevision, AgentThread,
    AgentThreadAdoption, AgentThreadKey, AgentThreadOwnership,
};
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

use super::AgentMonitor;
use crate::retry_delay::RetryDelay;

const STORE_RETRY_DELAY_MIN: Duration = Duration::from_secs(1);
const STORE_RETRY_DELAY_MAX: Duration = Duration::from_secs(30);
/// Bounds the threads a failing store keeps for its next attempt: every live thread and the
/// ended ones of several drains.
const AGENT_THREADS_UNSAVED_MAX: usize = 16 * AGENTS_MAX;
/// Bounds the reads of a thread's stored row that one report repeats while batches keep
/// committing during each read, after which it takes the thread up from its last read.
const AGENT_THREAD_ADOPTION_READS_MAX: usize = 4;

/// The store a server opened for its agent threads, and the threads it restores from it.
pub(crate) struct AgentThreadsStore {
    pub(crate) db: SqliteAppDb,
    pub(crate) identity: AgentStoreIdentity,
    /// This host's threads that had not ended, in the order the registry restores them.
    pub(crate) restored: Vec<AgentThread>,
    /// Where `mimux agents report` spools the reports a down server could not take.
    pub(crate) report_spool: std::path::PathBuf,
}

/// Whether an adoption takes a thread up from a stored row read before the last commit.
#[derive(Clone, Copy)]
enum StoredRead {
    /// Only when no batch committed since the read.
    Recheck,
    /// In any case.
    Stands,
}

/// Drained threads whose states the store does not hold yet.
#[derive(Default)]
struct UnsavedThreads {
    /// Left by a failed batch for the next.
    waiting: Vec<AgentThread>,
    /// In the batch committing now; they leave once it committed.
    in_flight: Vec<AgentThread>,
    /// Counts the committed batches, so a report that read a stored row meanwhile reads again.
    commits: u64,
}

impl UnsavedThreads {
    /// The thread's last drained state, newest first.
    fn get(&self, key: &AgentThreadKey) -> Option<&AgentThread> {
        self.waiting
            .iter()
            .chain(&self.in_flight)
            .find(|thread| thread.key == *key)
    }
}

pub(super) struct AgentThreadsWriter {
    pub(super) db: SqliteAppDb,
    pub(super) host: AgentHostName,
    pub(super) incarnation: AgentStoreIncarnation,
    dirty: Notify,
    /// Taken after a drain moved threads out of the registry and before they are stored, so a
    /// report that takes up a thread reads its last drained state. The report path takes it, so
    /// no store read or write waits while it is held.
    unsaved: Mutex<UnsavedThreads>,
    committed: watch::Sender<AgentSyncRevision>,
}

impl AgentThreadsWriter {
    pub(super) fn new(db: SqliteAppDb, identity: AgentStoreIdentity) -> Self {
        Self {
            db,
            host: identity.host,
            incarnation: identity.incarnation,
            dirty: Notify::new(),
            unsaved: Mutex::new(UnsavedThreads::default()),
            committed: watch::Sender::new(identity.sync_rev),
        }
    }

    /// Wakes the writer after a registry mutation; wakes coalesce until it drains.
    pub(super) fn mark_dirty(&self) {
        self.dirty.notify_one();
    }

    /// Tells replication watchers that this host's rows took revisions through `sync_rev`, once
    /// they committed. Commits of the writer and of reviews may finish out of order, so the
    /// revision only moves forward.
    pub(super) fn publish_committed(&self, sync_rev: AgentSyncRevision) {
        self.committed.send_if_modified(|committed| {
            let moved = sync_rev > *committed;
            if moved {
                *committed = sync_rev;
            }
            moved
        });
    }

    /// Follows the last sync revision this host's stored rows took.
    pub(super) fn committed(&self) -> watch::Receiver<AgentSyncRevision> {
        self.committed.subscribe()
    }

    fn unsaved(&self) -> MutexGuard<'_, UnsavedThreads> {
        self.unsaved.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl AgentMonitor {
    /// Lets go of the threads whose rows other hosts' claims took, with their drained states not
    /// stored yet, so no report takes one up from such a state. A batch committing one of them
    /// leaves it as the claim stored it.
    pub(super) fn yield_claimed(
        &self,
        writer: &AgentThreadsWriter,
        claims: &[(AgentThreadKey, AgentThreadOwnership)],
    ) {
        let yielded = |thread: &AgentThread| {
            claims.iter().any(|(key, claim)| {
                *key == thread.key
                    && claim.owner != thread.owner
                    && thread.ownership().yields_to(claim)
            })
        };
        let mut unsaved = writer.unsaved();
        unsaved.waiting.retain(|thread| !yielded(thread));
        unsaved.in_flight.retain(|thread| !yielded(thread));
        self.yield_threads(&writer.host, claims);
    }

    /// Applies a report that may register a thread the registry did not hold when it arrived,
    /// taking the thread up from its latest state: its last drained one, else its stored row,
    /// read without holding the writer's lock and read again when a batch committed meanwhile.
    pub(super) async fn report_adopting(&self, writer: &AgentThreadsWriter, report: AgentReport) {
        let mut read = None;
        for _ in 0..AGENT_THREAD_ADOPTION_READS_MAX {
            let commits = match self.adoption(writer, &report, read.as_ref(), StoredRead::Recheck) {
                Ok((adoption, unsaved)) => return self.apply_holding(report, adoption, unsaved),
                Err(commits) => commits,
            };
            read = Some((read_stored(writer, &report.thread).await, commits));
        }
        // Batches kept committing during every read, so the last read stands.
        if let Ok((adoption, unsaved)) =
            self.adoption(writer, &report, read.as_ref(), StoredRead::Stands)
        {
            self.apply_holding(report, adoption, unsaved);
        }
    }

    /// How `report` takes its thread up as the writer's unsaved threads and the registry hold it
    /// now, else from `read`, the stored row read after the commits it counts, with the writer's
    /// lock that keeps it so until the report applies. Fails with the commits so far when the
    /// row must be read again.
    fn adoption<'a>(
        &self,
        writer: &'a AgentThreadsWriter,
        report: &AgentReport,
        read: Option<&(Option<AgentThread>, u64)>,
        standing: StoredRead,
    ) -> Result<(AgentThreadAdoption, MutexGuard<'a, UnsavedThreads>), u64> {
        let unsaved = writer.unsaved();
        if self.lock().registry.knows(&report.thread) {
            return Ok((AgentThreadAdoption::Fresh, unsaved));
        }
        let held = match (unsaved.get(&report.thread), read, standing) {
            (Some(drained), _, _) => Some(drained.clone()),
            (None, Some((stored, _)), StoredRead::Stands) => stored.clone(),
            (None, Some((stored, commits)), StoredRead::Recheck) if *commits == unsaved.commits => {
                stored.clone()
            }
            (None, None, StoredRead::Stands) => None,
            (None, _, StoredRead::Recheck) => return Err(unsaved.commits),
        };
        let adoption = AgentThreadAdoption::decide(held, &writer.host, report, super::now());
        Ok((adoption, unsaved))
    }

    /// Applies `report` as `adoption` decided, then lets the writer drain the thread.
    fn apply_holding(
        &self,
        report: AgentReport,
        adoption: AgentThreadAdoption,
        unsaved: MutexGuard<'_, UnsavedThreads>,
    ) {
        self.apply_report(report, adoption);
        drop(unsaved);
    }

    /// Whether this host's store holds a row of `thread`, owned here or replicated; a store that
    /// cannot be read may.
    pub(super) async fn is_stored(&self, thread: &AgentThreadKey) -> bool {
        let Some(writer) = &self.0.writer else {
            return false;
        };
        match get_agent_thread::execute(
            GetAgentThread {
                key: thread.clone(),
            },
            &writer.db,
        )
        .await
        {
            Ok(stored) => stored.is_some(),
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "reading a stored agent thread failed"
                );
                true
            }
        }
    }

    /// Stores threads as the registry changes them until cancelled, then what is left. A failed
    /// batch is retried with backoff, joined by whatever changed meanwhile.
    pub(super) async fn write_behind(&self, cancellation: &CancellationToken) {
        let Some(writer) = &self.0.writer else {
            return;
        };
        let mut delays = RetryDelay::new(STORE_RETRY_DELAY_MIN, STORE_RETRY_DELAY_MAX);
        loop {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => break,
                () = writer.dirty.notified() => {}
            }
            match self.store_dirty(writer).await {
                Ok(()) => {
                    delays.after(true);
                }
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "storing agent threads failed");
                    tokio::select! {
                        () = cancellation.cancelled() => break,
                        () = tokio::time::sleep(delays.after(false)) => writer.mark_dirty(),
                    }
                }
            }
        }
        if let Err(error) = self.store_dirty(writer).await {
            tracing::error!(
                error = format!("{error:#}"),
                "storing agent threads at shutdown failed"
            );
        }
    }

    /// Drains the registry's changed threads and stores them with any a failed batch left; they
    /// stay readable as in flight until their batch commits, or wait for the next if it fails.
    async fn store_dirty(&self, writer: &AgentThreadsWriter) -> anyhow::Result<()> {
        let batch = {
            let mut unsaved = writer.unsaved();
            let drained = self.lock().registry.take_dirty(&writer.host);
            merge_unsaved(&mut unsaved.waiting, drained);
            if unsaved.waiting.is_empty() {
                return Ok(());
            }
            unsaved.in_flight = std::mem::take(&mut unsaved.waiting);
            unsaved.in_flight.clone()
        };
        let saved = save_agent_threads::execute(
            SaveAgentThreads {
                host: writer.host.clone(),
                threads: batch,
            },
            &writer.db,
        )
        .await;
        let mut unsaved = writer.unsaved();
        let in_flight = std::mem::take(&mut unsaved.in_flight);
        let saved = match saved {
            Ok(saved) => saved,
            Err(error) => {
                let newer = std::mem::replace(&mut unsaved.waiting, in_flight);
                merge_unsaved(&mut unsaved.waiting, newer);
                return Err(error);
            }
        };
        unsaved.commits = unsaved.commits.wrapping_add(1);
        if !saved.moved.is_empty() {
            self.yield_threads(&writer.host, &saved.moved);
        }
        drop(unsaved);
        writer.publish_committed(saved.sync_rev);
        Ok(())
    }
}

/// The stored row of `thread`, or none when it cannot be read, so the report registers it anew.
async fn read_stored(writer: &AgentThreadsWriter, thread: &AgentThreadKey) -> Option<AgentThread> {
    match get_agent_thread::execute(
        GetAgentThread {
            key: thread.clone(),
        },
        &writer.db,
    )
    .await
    {
        Ok(stored) => stored.map(|stored| stored.thread),
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "reading a stored agent thread failed; the report registers it anew"
            );
            None
        }
    }
}

/// Adds a drain to the threads a failed batch left, where a drained thread's newer state replaces
/// its unsaved one, and keeps the most recently active within the bound.
fn merge_unsaved(unsaved: &mut Vec<AgentThread>, drained: Vec<AgentThread>) {
    if unsaved.is_empty() {
        *unsaved = drained;
        return;
    }
    let mut positions: HashMap<_, _> = unsaved
        .iter()
        .enumerate()
        .map(|(position, thread)| (thread.key.clone(), position))
        .collect();
    for thread in drained {
        if let Some(&position) = positions.get(&thread.key) {
            unsaved[position] = thread;
        } else {
            positions.insert(thread.key.clone(), unsaved.len());
            unsaved.push(thread);
        }
    }
    if unsaved.len() > AGENT_THREADS_UNSAVED_MAX {
        unsaved.sort_by_key(|thread| std::cmp::Reverse(thread.last_activity_at()));
        let dropped = unsaved.len() - AGENT_THREADS_UNSAVED_MAX;
        unsaved.truncate(AGENT_THREADS_UNSAVED_MAX);
        tracing::warn!(dropped, "dropping unsaved agent threads past their bound");
    }
}

#[cfg(test)]
pub(super) mod tests {
    use mimux_application::{
        agents::open_agent_store::{self, OpenAgentStore},
        ports::app_db::{AppDb as _, AppDbTransaction as _},
    };
    use mimux_models::{
        agents::{
            AgentConversationId, AgentEvent, AgentHarness, AgentSessionEndReason,
            AgentSessionStartSource, AgentStoreIncarnation, AgentSubagentId, AgentTaskIds,
            AgentTime,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;
    use crate::remote_hosts::RemoteHosts;

    /// A monitor that stores its threads in a database in `directory`, whose pool the test may
    /// exhaust, and spools reports there.
    pub(in crate::agents) async fn stored_monitor(
        directory: &std::path::Path,
    ) -> (AgentMonitor, SqliteAppDb, sqlx::SqlitePool) {
        let pool = mimux_infra::db::build_runtime_pool(&directory.join("mimux.db"))
            .await
            .unwrap();
        let db = SqliteAppDb::new(pool.clone());
        let opened = open_agent_store::execute(
            OpenAgentStore {
                host: AgentHostName::try_new("tower".to_owned()).unwrap(),
                fresh_incarnation: AgentStoreIncarnation::new(1),
                now: AgentTime::from_unix_micros(0),
            },
            &db,
        )
        .await
        .unwrap();
        let monitor = AgentMonitor::new(
            None,
            RemoteHosts::new(Vec::new(), mimux_infra::ssh::SshRemoteHosts::default()),
            crate::tasks_module::ModuleTaskTracker::default(),
            None,
            Some(AgentThreadsStore {
                db: db.clone(),
                identity: opened.identity,
                restored: opened.threads,
                report_spool: directory.join("agent-reports.spool"),
            }),
            mimux_infra::agent_processes::AgentHomes::default(),
            None,
        );
        (monitor, db, pool)
    }

    fn key(conversation: &str) -> AgentThreadKey {
        AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        }
    }

    fn reported(conversation: &str, at: u32, event: AgentEvent) -> AgentReport {
        AgentReport {
            thread: key(conversation),
            pane: TerminalPaneId::new(1),
            observed_at: AgentTime::from_unix_micros(at.into()),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        }
    }

    fn started(conversation: &str, at: u32) -> AgentReport {
        AgentReport {
            pane: TerminalPaneId::new(at),
            ..reported(
                conversation,
                at,
                AgentEvent::SessionStarted(AgentSessionStartSource::Other),
            )
        }
    }

    /// Whether `holds` comes true within a few seconds.
    pub(in crate::agents) async fn holds_soon(holds: impl Fn() -> bool) -> bool {
        for _ in 0..500 {
            if holds() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        holds()
    }

    /// Stores threads as the monitor changes them until the returned token is cancelled.
    fn write_behind(monitor: &AgentMonitor) -> (CancellationToken, tokio::task::JoinHandle<()>) {
        let cancellation = CancellationToken::new();
        let writing = (monitor.clone(), cancellation.clone());
        let writer = tokio::spawn(async move { writing.0.write_behind(&writing.1).await });
        (cancellation, writer)
    }

    #[tokio::test]
    async fn each_committed_batch_moves_the_committed_revision_to_its_last_row() {
        let directory = tempfile::tempdir().unwrap();
        let (monitor, db, _) = stored_monitor(directory.path()).await;
        let (_, mut committed) = monitor.sync_source().unwrap();
        assert_eq!(*committed.borrow_and_update(), AgentSyncRevision::new(0));
        let (cancellation, writer) = write_behind(&monitor);

        for (conversation, at) in [("a", 1), ("b", 2)] {
            monitor.apply_report(started(conversation, at), AgentThreadAdoption::Fresh);
            tokio::time::timeout(Duration::from_secs(5), committed.changed())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                *committed.borrow_and_update(),
                AgentSyncRevision::new(at.into())
            );
        }
        cancellation.cancel();
        writer.await.unwrap();
        db.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_report_takes_a_thread_up_from_its_drained_state_while_the_store_is_busy() {
        let directory = tempfile::tempdir().unwrap();
        let (monitor, db, _) = stored_monitor(directory.path()).await;
        let (_, mut committed) = monitor.sync_source().unwrap();
        let (cancellation, writer) = write_behind(&monitor);
        monitor.apply_report(started("a", 1), AgentThreadAdoption::Fresh);
        tokio::time::timeout(Duration::from_secs(5), committed.changed())
            .await
            .unwrap()
            .unwrap();
        let registered = monitor.lock().registry.version_of(&key("a")).unwrap();

        // Another write holds the store while the writer drains the thread's end.
        let busy = db.begin_write().await.unwrap();
        monitor.apply_report(
            reported(
                "a",
                2,
                AgentEvent::SessionEnded(AgentSessionEndReason::Other),
            ),
            AgentThreadAdoption::Fresh,
        );
        assert!(holds_soon(|| !monitor.lock().registry.knows(&key("a"))).await);

        let accepted = tokio::time::timeout(
            Duration::from_secs(1),
            monitor.accept_report(started("a", 3)),
        )
        .await;
        assert!(accepted.is_ok(), "the report waited for the store");
        let revived = monitor.lock().registry.version_of(&key("a")).unwrap();
        assert!(
            revived.owner_epoch > registered.owner_epoch,
            "{registered:?} {revived:?}"
        );
        busy.rollback().await.unwrap();
        cancellation.cancel();
        writer.await.unwrap();
        db.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_report_that_cannot_register_an_unknown_thread_reads_no_store() {
        let directory = tempfile::tempdir().unwrap();
        let (monitor, db, pool) = stored_monitor(directory.path()).await;
        let mut connections = Vec::new();
        for _ in 0..pool.options().get_max_connections() {
            connections.push(pool.acquire().await.unwrap());
        }

        let stopped =
            AgentEvent::SubagentStopped(AgentSubagentId::try_new("a".to_owned()).unwrap());
        let accepted = tokio::time::timeout(
            Duration::from_secs(1),
            monitor.accept_report(reported("unknown", 1, stopped)),
        )
        .await;
        assert!(accepted.is_ok(), "the report waited for the store");
        assert!(!monitor.lock().registry.knows(&key("unknown")));
        drop(connections);
        db.shutdown().await.unwrap();
    }
}
