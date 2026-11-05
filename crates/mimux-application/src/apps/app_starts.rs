//! The start attempts each app's mounts share: at most one runs per app at a time, and at most
//! one starts per app a minute.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use mimux_models::apps::AppId;
use tokio::sync::OwnedMutexGuard;

use crate::ports::AppStartError;

/// How long after one start another may begin, so a crashing app cannot be restarted in a loop.
pub const APP_START_INTERVAL_MIN: Duration = Duration::from_mins(1);

#[derive(Clone, Default)]
pub struct AppStarts {
    slots: Arc<Mutex<HashMap<AppId, AppStartSlot>>>,
    running: Arc<Mutex<RunningStarts>>,
}

/// The starts running, at most one per app, so shutdown can end them and admit no more.
#[derive(Default)]
struct RunningStarts {
    tasks: tokio::task::JoinSet<()>,
    closed: bool,
}

#[derive(Clone, Default)]
struct AppStartSlot {
    /// Held while a start runs, so mounts arriving meanwhile wait for its outcome.
    last_attempt: Arc<tokio::sync::Mutex<Option<AppStartAttempt>>>,
    phase: Arc<Mutex<AppStartPhase>>,
}

/// What clients see of an app's starts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AppStartPhase {
    #[default]
    Idle,
    Starting,
    /// The last start failed; it holds until the next one.
    Failed,
}

#[derive(Clone, Copy, Debug)]
pub struct AppStartAttempt {
    pub started_at: Instant,
    pub succeeded: bool,
}

impl AppStartAttempt {
    /// Whether it began too recently for another start to begin at `now`.
    #[must_use]
    pub fn holds_off(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started_at) < APP_START_INTERVAL_MIN
    }
}

impl AppStarts {
    #[must_use]
    pub fn phase(&self, app: &AppId) -> AppStartPhase {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(app)
            .map_or(AppStartPhase::Idle, |slot| {
                *slot.phase.lock().unwrap_or_else(PoisonError::into_inner)
            })
    }

    /// Waits for a start of `app` that is running to end, then holds the app's turn until the
    /// returned guard drops.
    pub async fn turn(&self, app: &AppId) -> AppStartTurn {
        let slot = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(app.clone())
            .or_default()
            .clone();
        AppStartTurn {
            last_attempt: slot.last_attempt.lock_owned().await,
            phase: slot.phase,
            begun: false,
        }
    }

    /// Runs `start` holding `turn` on a task this table owns, so the start, and the turn with
    /// it, finishes even when the mount that began it is cancelled. `None` means shutdown ended
    /// it first, or had begun, so it never ran.
    pub async fn run<Start>(
        &self,
        mut turn: AppStartTurn,
        now: Instant,
        start: Start,
    ) -> Option<Result<(), AppStartError>>
    where
        Start: Future<Output = Result<(), AppStartError>> + Send + 'static,
    {
        let (outcome_sender, outcome) = tokio::sync::oneshot::channel();
        {
            let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            if running.closed {
                return None;
            }
            turn.begin(now);
            while running.tasks.try_join_next().is_some() {}
            running.tasks.spawn(async move {
                let outcome = start.await;
                turn.finish(outcome.is_ok());
                let _ = outcome_sender.send(outcome);
            });
        }
        outcome.await.ok()
    }

    /// Ends the starts still running, waits for them to stop, and runs no more.
    pub async fn shutdown(&self) {
        let mut tasks = {
            let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            running.closed = true;
            std::mem::take(&mut running.tasks)
        };
        tasks.shutdown().await;
    }
}

/// One mount's exclusive turn at starting an app.
pub struct AppStartTurn {
    last_attempt: OwnedMutexGuard<Option<AppStartAttempt>>,
    phase: Arc<Mutex<AppStartPhase>>,
    begun: bool,
}

impl AppStartTurn {
    #[must_use]
    pub fn last_attempt(&self) -> Option<AppStartAttempt> {
        *self.last_attempt
    }

    fn begin(&mut self, now: Instant) {
        *self.last_attempt = Some(AppStartAttempt {
            started_at: now,
            succeeded: false,
        });
        self.begun = true;
        self.set_phase(AppStartPhase::Starting);
    }

    fn finish(mut self, succeeded: bool) {
        if let Some(attempt) = self.last_attempt.as_mut() {
            attempt.succeeded = succeeded;
        }
        self.begun = false;
        self.set_phase(if succeeded {
            AppStartPhase::Idle
        } else {
            AppStartPhase::Failed
        });
    }

    fn set_phase(&self, phase: AppStartPhase) {
        *self.phase.lock().unwrap_or_else(PoisonError::into_inner) = phase;
    }
}

impl Drop for AppStartTurn {
    /// A start that shutdown ended counts as failed rather than starting forever.
    fn drop(&mut self) {
        if self.begun {
            self.set_phase(AppStartPhase::Failed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> AppId {
        AppId::try_new("app".to_owned()).unwrap()
    }

    #[test]
    fn a_start_holds_off_the_next_for_a_minute() {
        let now = Instant::now();
        let attempt = AppStartAttempt {
            started_at: now,
            succeeded: true,
        };
        assert!(attempt.holds_off(now + Duration::from_secs(59)));
        assert!(!attempt.holds_off(now + APP_START_INTERVAL_MIN));
    }

    async fn start_finishing(
        succeeded: tokio::sync::oneshot::Receiver<bool>,
    ) -> Result<(), AppStartError> {
        match succeeded.await {
            Ok(true) => Ok(()),
            _ => Err(AppStartError(anyhow::anyhow!("exit status 3"))),
        }
    }

    async fn run_owned(
        starts: AppStarts,
        turn: AppStartTurn,
        start: impl Future<Output = Result<(), AppStartError>> + Send + 'static,
    ) -> Option<Result<(), AppStartError>> {
        starts.run(turn, Instant::now(), start).await
    }

    #[tokio::test]
    async fn runs_report_starting_then_their_outcome() {
        let starts = AppStarts::default();
        assert_eq!(starts.phase(&app()), AppStartPhase::Idle);
        let turn = starts.turn(&app()).await;
        assert!(turn.last_attempt().is_none());
        let (finish, finished) = tokio::sync::oneshot::channel();
        let running = tokio::spawn(run_owned(starts.clone(), turn, start_finishing(finished)));
        tokio::task::yield_now().await;
        assert_eq!(starts.phase(&app()), AppStartPhase::Starting);
        finish.send(false).unwrap();
        assert!(matches!(running.await.unwrap(), Some(Err(_))));
        assert_eq!(starts.phase(&app()), AppStartPhase::Failed);

        let turn = starts.turn(&app()).await;
        assert!(
            turn.last_attempt()
                .is_some_and(|attempt| !attempt.succeeded)
        );
        let outcome = starts.run(turn, Instant::now(), async { Ok(()) }).await;
        assert!(matches!(outcome, Some(Ok(()))));
        assert_eq!(starts.phase(&app()), AppStartPhase::Idle);
    }

    #[tokio::test]
    async fn a_cancelled_mount_leaves_its_start_running_until_shutdown_ends_it() {
        let starts = AppStarts::default();
        let turn = starts.turn(&app()).await;
        let mount = starts.run(turn, Instant::now(), std::future::pending());
        assert!(
            tokio::time::timeout(Duration::from_millis(20), mount)
                .await
                .is_err()
        );
        assert_eq!(starts.phase(&app()), AppStartPhase::Starting);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), starts.turn(&app()))
                .await
                .is_err()
        );
        starts.shutdown().await;
        assert_eq!(starts.phase(&app()), AppStartPhase::Failed);
        let turn = starts.turn(&app()).await;
        assert!(turn.last_attempt().is_some());
        assert!(
            starts
                .run(turn, Instant::now(), async { Ok(()) })
                .await
                .is_none()
        );
        assert_eq!(starts.phase(&app()), AppStartPhase::Failed);
    }

    #[tokio::test]
    async fn a_second_turn_waits_for_the_first_to_end() {
        let starts = AppStarts::default();
        let first = starts.turn(&app()).await;
        let second = tokio::time::timeout(Duration::from_millis(20), starts.turn(&app())).await;
        assert!(second.is_err());
        drop(first);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), starts.turn(&app()))
                .await
                .is_ok()
        );
    }
}
