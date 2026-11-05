//! Follows whether the computer the app calls still answers while the page is visible. After a
//! confirmed outage the app moves to another paired computer that answers; while it uses another
//! computer, it watches for the preferred one so the user can return to it.

use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{AbortHandle, Abortable, Either, select},
};
use leptos::{prelude::*, task::spawn_local};
use mimux_models::connections::ConnectionOrigin;
use mimux_transport::Millis;

use super::{
    authentication_gate::{AuthenticationState, ConnectionSession},
    computer_choice::{check_computer, choose_answering_computer},
    computer_failover::{
        ComputerCheck, ComputerProbe, ComputerReachability, PREFERRED_CHECK_INTERVAL_MS,
        ReachabilityVerdict,
    },
    computer_launch::LaunchReachability,
    computers::{self, ComputerChange, ComputerSelection},
};
use crate::shared::{
    error::log_error,
    foreground::{ForegroundContext, ForegroundEvent, now_ms},
};

/// Whether the preferred computer answers while the app uses another one.
#[derive(Clone, Copy)]
pub(crate) struct PreferredComputerStatus {
    pub(super) answering: RwSignal<bool>,
}

/// Starts following reachability when the app knows another computer it could call.
pub(super) fn follow_computer_reachability(session: ConnectionSession) -> PreferredComputerStatus {
    let status = PreferredComputerStatus {
        answering: RwSignal::new(false),
    };
    let selection = expect_context::<ComputerSelection>();
    if !selection.has_alternatives() {
        return status;
    }
    let reachability =
        if use_context::<LaunchReachability>().is_some_and(|launch| launch.unanswered) {
            ComputerReachability::unreachable()
        } else {
            ComputerReachability::default()
        };
    let foreground = expect_context::<ForegroundContext>();
    let (resumed_sender, resumed) = futures_channel::mpsc::unbounded::<()>();
    let subscription = foreground.subscribe(move |event| {
        if let ForegroundEvent::Resumed = event {
            let _ = resumed_sender.unbounded_send(());
        }
    });
    let (abort, registration) = AbortHandle::new_pair();
    let watcher = ReachabilityWatcher {
        selection,
        session,
        status,
        foreground,
        resumed,
        reachability,
    };
    spawn_local(
        Abortable::new(
            async move {
                let _subscription = subscription;
                watcher.run().await;
            },
            registration,
        )
        .map(|_| ()),
    );
    on_cleanup(move || abort.abort());
    status
}

struct ReachabilityWatcher {
    selection: ComputerSelection,
    session: ConnectionSession,
    status: PreferredComputerStatus,
    foreground: ForegroundContext,
    resumed: futures_channel::mpsc::UnboundedReceiver<()>,
    reachability: ComputerReachability,
}

impl ReachabilityWatcher {
    async fn run(mut self) {
        let mut preferred_checked_at = None::<Millis>;
        while self.follow_once(&mut preferred_checked_at).await {}
    }

    /// Checks the selected computer once, and the preferred one when due, returning `false` once
    /// the app reloads on another computer.
    async fn follow_once(&mut self, preferred_checked_at: &mut Option<Millis>) -> bool {
        let streaming = crate::shared::streaming::is_session_open();
        if self
            .wait(self.reachability.next_check_delay(streaming))
            .await
        {
            *preferred_checked_at = None;
        }
        match self.check_selected().await {
            ReachabilityVerdict::Answering => self.recover(),
            ReachabilityVerdict::Doubtful => {}
            ReachabilityVerdict::Unreachable => return !self.leave_unreachable_computer().await,
        }
        let preferred_due = preferred_checked_at.is_none_or(|checked_at| {
            now_ms().saturating_sub(checked_at) >= PREFERRED_CHECK_INTERVAL_MS
        });
        if self.selection.is_fallback() && preferred_due {
            *preferred_checked_at = Some(now_ms());
            let probe = check_computer(&self.selection.preferred).await;
            self.status
                .answering
                .try_set(probe == ComputerProbe::Paired);
        }
        true
    }

    async fn check_selected(&mut self) -> ReachabilityVerdict {
        let started_at = now_ms();
        let probe = check_computer(&self.selection.selected).await;
        self.reachability.record(ComputerCheck {
            probe,
            started_at,
            finished_at: now_ms(),
        })
    }

    /// Reports the outage and reloads on another computer that answers, returning whether the
    /// reload started.
    async fn leave_unreachable_computer(&self) -> bool {
        self.session
            .state
            .try_set(AuthenticationState::Disconnected);
        match self.answering_alternative().await {
            Some(origin) => self.fall_back_to(&origin),
            None => false,
        }
    }

    /// Waits `delay_ms` while the page is visible, and returns early with `true` when the page
    /// returns to the foreground. A page hidden during the delay is checked only once it returns.
    /// The stream session closing ends the wait too, since it may report the computer's loss.
    async fn wait(&mut self, delay_ms: Millis) -> bool {
        if self.wait_until_visible().await {
            return true;
        }
        let timeout =
            gloo_timers::future::TimeoutFuture::new(u32::try_from(delay_ms).unwrap_or(u32::MAX));
        let session_closed = std::pin::pin!(crate::shared::streaming::session_closed());
        let interrupted = select(timeout, session_closed);
        match select(self.resumed.next(), interrupted).await {
            Either::Left(_) => true,
            Either::Right(_) => self.wait_until_visible().await,
        }
    }

    /// Returns whether the page had to return to the foreground first.
    async fn wait_until_visible(&mut self) -> bool {
        let mut resumed = false;
        while !self.foreground.is_visible_untracked() {
            if self.resumed.next().await.is_none() {
                std::future::pending::<()>().await;
            }
            resumed = true;
        }
        resumed
    }

    /// Restores an app that lost its computer, rechecking it through the authentication gate.
    fn recover(&self) {
        if self.session.state.try_get_untracked() == Some(AuthenticationState::Disconnected) {
            self.session
                .refresh
                .try_update(|value| *value = value.wrapping_add(1));
        }
    }

    async fn answering_alternative(&self) -> Option<ConnectionOrigin> {
        let mut candidates = self.selection.candidates();
        candidates.record(&self.selection.selected, ComputerProbe::Unreachable);
        let chosen = choose_answering_computer(candidates, 0, || {}).await;
        (chosen.origin != self.selection.selected && chosen.answered).then_some(chosen.origin)
    }

    /// Reloads the app on `origin`, reporting whether the reload started.
    fn fall_back_to(&self, origin: &ConnectionOrigin) -> bool {
        match computers::change(&self.selection, ComputerChange::FallBackTo(origin)) {
            Ok(()) => true,
            Err(error) => {
                log_error("moving to another computer failed", error);
                false
            }
        }
    }
}
