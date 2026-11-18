//! Progress of setup commands started in session worktrees since the server started.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use pwf_models::{
    session::{SESSION_SETUP_DURATION_MAX, SessionBranch, SessionSetupId},
    task::{TaskId, TaskTimestamp},
};
use pwf_wire::task::session::{
    ReportSessionSetupFinished, ReportSessionSetupStarted, SessionSetup, SessionSetupStart,
    SessionSetupStatus,
};
use tokio::sync::watch;

/// Past the setup limit, covers the supervisor's termination grace and its finish report.
const SETUP_REPORT_SLACK: Duration = Duration::from_mins(1);

#[derive(Debug)]
pub struct SessionSetups {
    setups: Mutex<BTreeMap<TaskId, RecordedSetup>>,
    finishes: watch::Sender<()>,
    abandon_after: Duration,
}

#[derive(Debug, Clone)]
struct RecordedSetup {
    setup_id: SessionSetupId,
    /// Compact identity of the session's task set, which names the worktree the setup runs in.
    worktree_name: SessionBranch,
    started: Instant,
    setup: SessionSetup,
}

impl Default for SessionSetups {
    fn default() -> Self {
        Self::with_abandon_after(SESSION_SETUP_DURATION_MAX + SETUP_REPORT_SLACK)
    }
}

impl SessionSetups {
    fn with_abandon_after(abandon_after: Duration) -> Self {
        Self {
            setups: Mutex::default(),
            finishes: watch::Sender::default(),
            abandon_after,
        }
    }

    fn setups(&self) -> MutexGuard<'_, BTreeMap<TaskId, RecordedSetup>> {
        // Each update replaces whole values, so a poisoned lock still holds consistent entries.
        self.setups.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_supervised(&self, recorded: &RecordedSetup) -> bool {
        recorded.setup.status == SessionSetupStatus::Running
            && recorded.started.elapsed() < self.abandon_after
    }

    /// Marks the setup of every task of one session as running, replacing earlier progress, unless
    /// a live setup of the same session's worktree must finish first.
    pub fn record_started(
        &self,
        report: ReportSessionSetupStarted,
        setup_id: SessionSetupId,
        started_at: TaskTimestamp,
    ) -> SessionSetupStart {
        let worktree_name = report.task_ids.branch();
        let mut setups = self.setups();
        let running = report
            .task_ids
            .iter()
            .filter_map(|task_id| setups.get(task_id))
            .find(|recorded| {
                recorded.worktree_name == worktree_name && self.is_supervised(recorded)
            });
        if let Some(running) = running {
            return SessionSetupStart::AlreadyRunning {
                log_path: running.setup.log_path.clone(),
            };
        }
        let recorded = RecordedSetup {
            setup_id: setup_id.clone(),
            worktree_name,
            started: Instant::now(),
            setup: SessionSetup {
                status: SessionSetupStatus::Running,
                log_path: report.log_path,
                started_at,
            },
        };
        for task_id in report.task_ids.iter() {
            setups.insert(task_id.clone(), recorded.clone());
        }
        SessionSetupStart::Started { setup_id }
    }

    /// Finishes the recorded setups this report's ID started. Tasks since taken over by another
    /// setup, or without one, stay as they are. The real result replaces an abandonment.
    pub fn record_finished(&self, report: &ReportSessionSetupFinished) {
        let mut setups = self.setups();
        for task_id in report.task_ids.iter() {
            if let Some(recorded) = setups
                .get_mut(task_id)
                .filter(|recorded| recorded.setup_id == report.setup_id)
            {
                recorded.setup.status = report.outcome.into();
            }
        }
        drop(setups);
        self.finishes.send_replace(());
    }

    #[must_use]
    pub fn get(&self, task_id: &TaskId) -> Option<SessionSetup> {
        let setups = self.setups();
        let recorded = setups.get(task_id)?;
        let mut setup = recorded.setup.clone();
        if setup.status == SessionSetupStatus::Running && !self.is_supervised(recorded) {
            setup.status = SessionSetupStatus::Abandoned;
        }
        Some(setup)
    }

    /// Waits until the task's setup is no longer running; callers bound this wait. Abandonment
    /// wakes nobody, so a caller rereads with [`Self::get`] when its bound expires.
    pub async fn wait_finished(&self, task_id: &TaskId) -> Option<SessionSetup> {
        let mut finishes = self.finishes.subscribe();
        loop {
            let setup = self.get(task_id);
            let running = setup
                .as_ref()
                .is_some_and(|setup| setup.status == SessionSetupStatus::Running);
            if !running || finishes.changed().await.is_err() {
                return setup;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use futures::FutureExt as _;
    use pwf_models::session::SessionTaskIds;
    use pwf_wire::task::session::SessionSetupOutcome;

    use super::*;

    fn task_id(raw: &str) -> TaskId {
        raw.parse().unwrap()
    }

    fn setup_id(raw: &str) -> SessionSetupId {
        raw.parse().unwrap()
    }

    fn task_ids(raw: &[&str]) -> SessionTaskIds {
        SessionTaskIds::try_new(raw.iter().map(|id| task_id(id))).unwrap()
    }

    fn start(setups: &SessionSetups, tasks: &[&str], log: &str, id: &str) -> SessionSetupStart {
        setups.record_started(
            ReportSessionSetupStarted {
                task_ids: task_ids(tasks),
                log_path: log.into(),
            },
            setup_id(id),
            "2026-10-15T11:03:00-03:00".parse().unwrap(),
        )
    }

    fn finish(setups: &SessionSetups, tasks: &[&str], id: &str, outcome: SessionSetupOutcome) {
        setups.record_finished(&ReportSessionSetupFinished {
            task_ids: task_ids(tasks),
            setup_id: setup_id(id),
            outcome,
        });
    }

    fn status(setups: &SessionSetups, task: &str) -> Option<SessionSetupStatus> {
        setups.get(&task_id(task)).map(|setup| setup.status)
    }

    #[test]
    fn finishing_keeps_the_started_record_and_ignores_unstarted_tasks() {
        let setups = SessionSetups::default();
        start(&setups, &["FOO-0001"], "/state/foo1.log", "first");
        finish(
            &setups,
            &["FOO-0001", "FOO-0002"],
            "first",
            SessionSetupOutcome::Failed { exit_code: Some(3) },
        );

        assert_eq!(
            setups.get(&task_id("FOO-0001")),
            Some(SessionSetup {
                status: SessionSetupStatus::Failed { exit_code: Some(3) },
                log_path: "/state/foo1.log".into(),
                started_at: "2026-10-15T11:03:00-03:00".parse().unwrap(),
            })
        );
        assert_eq!(status(&setups, "FOO-0002"), None);
    }

    #[test]
    fn a_running_setup_blocks_a_new_one_for_the_same_tasks_in_any_order() {
        let setups = SessionSetups::default();
        let started = start(&setups, &["FOO-0001", "FOO-0002"], "/first.log", "first");
        assert_eq!(
            started,
            SessionSetupStart::Started {
                setup_id: setup_id("first")
            }
        );

        let blocked = start(&setups, &["FOO-0002", "FOO-0001"], "/second.log", "second");
        assert_eq!(
            blocked,
            SessionSetupStart::AlreadyRunning {
                log_path: "/first.log".into()
            }
        );
        assert_eq!(
            setups.get(&task_id("FOO-0001")).unwrap().log_path,
            Path::new("/first.log")
        );

        finish(
            &setups,
            &["FOO-0001", "FOO-0002"],
            "first",
            SessionSetupOutcome::Succeeded,
        );
        assert!(matches!(
            start(&setups, &["FOO-0001", "FOO-0002"], "/third.log", "third"),
            SessionSetupStart::Started { .. }
        ));
    }

    #[test]
    fn a_finish_with_another_id_leaves_a_newer_setup_running() {
        let setups = SessionSetups::default();
        start(&setups, &["FOO-0001", "FOO-0002"], "/both.log", "both");
        // A different task set runs in its own worktree, so it starts and takes over FOO-0001.
        assert!(matches!(
            start(&setups, &["FOO-0001"], "/one.log", "one"),
            SessionSetupStart::Started { .. }
        ));

        finish(
            &setups,
            &["FOO-0001", "FOO-0002"],
            "both",
            SessionSetupOutcome::Succeeded,
        );

        assert_eq!(
            status(&setups, "FOO-0001"),
            Some(SessionSetupStatus::Running)
        );
        assert_eq!(
            status(&setups, "FOO-0002"),
            Some(SessionSetupStatus::Succeeded)
        );
    }

    #[test]
    fn a_setup_past_its_deadline_is_abandoned_and_stops_blocking() {
        let setups = SessionSetups::with_abandon_after(Duration::ZERO);
        start(&setups, &["FOO-0001"], "/first.log", "first");
        assert_eq!(
            status(&setups, "FOO-0001"),
            Some(SessionSetupStatus::Abandoned)
        );

        assert!(matches!(
            start(&setups, &["FOO-0001"], "/second.log", "second"),
            SessionSetupStart::Started { .. }
        ));
        finish(
            &setups,
            &["FOO-0001"],
            "first",
            SessionSetupOutcome::Succeeded,
        );
        assert_eq!(
            setups.get(&task_id("FOO-0001")).unwrap().log_path,
            Path::new("/second.log")
        );
    }

    #[test]
    fn the_real_result_replaces_an_abandonment() {
        let setups = SessionSetups::with_abandon_after(Duration::ZERO);
        start(&setups, &["FOO-0001"], "/first.log", "first");

        finish(
            &setups,
            &["FOO-0001"],
            "first",
            SessionSetupOutcome::Failed { exit_code: Some(3) },
        );

        assert_eq!(
            status(&setups, "FOO-0001"),
            Some(SessionSetupStatus::Failed { exit_code: Some(3) })
        );
    }

    #[tokio::test]
    async fn waiting_returns_when_the_setup_finishes_and_at_once_when_nothing_is_running() {
        let setups = SessionSetups::default();
        assert_eq!(setups.wait_finished(&task_id("FOO-0001")).await, None);

        start(&setups, &["FOO-0001"], "/first.log", "first");
        let task = task_id("FOO-0001");
        let mut waiting = std::pin::pin!(setups.wait_finished(&task));
        assert_eq!(waiting.as_mut().now_or_never(), None);
        finish(
            &setups,
            &["FOO-0001"],
            "first",
            SessionSetupOutcome::Succeeded,
        );
        assert_eq!(
            waiting.await.map(|setup| setup.status),
            Some(SessionSetupStatus::Succeeded)
        );

        let abandoned = SessionSetups::with_abandon_after(Duration::ZERO);
        start(&abandoned, &["FOO-0001"], "/first.log", "first");
        assert_eq!(
            abandoned
                .wait_finished(&task_id("FOO-0001"))
                .await
                .map(|setup| setup.status),
            Some(SessionSetupStatus::Abandoned)
        );
    }
}
