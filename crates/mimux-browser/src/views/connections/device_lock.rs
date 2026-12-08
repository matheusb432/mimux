//! The lock a device with a passcode keeps over the app: the gate that shows the lock screen
//! instead of the app while this tab holds no usable unlock, and what moves the lock.
//!
//! Lock state changes only from the box the app calls and from unlock results; another box that
//! holds the device locked is only no place to move to.

pub(crate) mod kept_unlock;
mod lock_screen;
pub(crate) mod passcode_marker;
mod unlock;

use jiff::Timestamp;
use leptos::prelude::*;
use leptos_use_event_listener::use_event_listener;
use mimux_models::connections::{
    ConnectionAuthenticationAccess, ConnectionOrigin, DeviceLockState, device_lock::DeviceUnlock,
};

use self::{lock_screen::LockScreen, passcode_marker::PasscodeMarker};
use super::gateway::Gateway;
use crate::{
    shared::{error::log_warning, wall_clock},
    views::settings::push_device::{self, PushDeviceError},
};

/// What a box said about this device's lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LockAnswer {
    /// It holds this device locked.
    Locked,
    /// It lets this device in with its unlock.
    Unlocked,
    /// It asks this device for no passcode, holding when it cleared one when it did.
    NotRequired { cleared_at: Option<Timestamp> },
    /// It does not recognize this device, as after the device was revoked or paired again.
    Unpaired,
    /// It does not say: a box that predates passcodes.
    Unknown,
}

impl LockAnswer {
    pub(crate) const fn from_access(access: &ConnectionAuthenticationAccess) -> Self {
        match access {
            ConnectionAuthenticationAccess::Locked { .. } => Self::Locked,
            ConnectionAuthenticationAccess::Authenticated {
                lock: Some(DeviceLockState::Unlocked),
                ..
            } => Self::Unlocked,
            ConnectionAuthenticationAccess::Authenticated {
                lock: Some(DeviceLockState::NotRequired { cleared_at }),
                ..
            } => Self::NotRequired {
                cleared_at: *cleared_at,
            },
            ConnectionAuthenticationAccess::Authenticated { lock: None, .. } => Self::Unknown,
            ConnectionAuthenticationAccess::Unauthenticated => Self::Unpaired,
        }
    }
}

/// How an answer from the box the app calls moves the lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LockChange {
    Keep,
    /// The device has a passcode: mark it, which forgets the saved workspace the first time.
    Mark,
    /// The device must unlock: mark it, and drop this tab's unlock.
    Lock,
    /// The device's passcode was cleared after the app marked it, or the device is no longer
    /// paired, so the app shows its pairing.
    Forget,
}

/// The change `answer` from the box the app calls makes to a device marked by `marker`. A clear
/// older than the marker, or an answer that does not say, keeps the marker, so an outdated box
/// cannot open a device; a box that no longer recognizes the device forgets it, since the device
/// must pair again and its pairing sets its passcode anew.
fn lock_change(marker: Option<PasscodeMarker>, answer: LockAnswer) -> LockChange {
    match (marker, answer) {
        (_, LockAnswer::Locked) => LockChange::Lock,
        (None, LockAnswer::Unlocked) => LockChange::Mark,
        (
            Some(marker),
            LockAnswer::NotRequired {
                cleared_at: Some(cleared_at),
            },
        ) if cleared_at > marker.set_at => LockChange::Forget,
        (Some(_), LockAnswer::Unpaired) => LockChange::Forget,
        _ => LockChange::Keep,
    }
}

/// The device's lock as this tab holds it.
#[derive(Clone, Copy)]
pub(crate) struct DeviceLock {
    gateway: Gateway,
    marker: RwSignal<Option<PasscodeMarker>>,
    /// This tab holds an unlock it may still use.
    unlocked: RwSignal<bool>,
}

impl DeviceLock {
    /// Reads the marker and this tab's unlock, keeping the unlock only while it is usable, and
    /// sends it on every call of `gateway`.
    fn start(gateway: Gateway) -> Self {
        let lock = Self {
            gateway,
            marker: RwSignal::new(passcode_marker::load()),
            unlocked: RwSignal::new(false),
        };
        lock.apply_kept_unlock();
        if lock.has_passcode_untracked() {
            end_push_subscription();
        }
        gateway.observe_device_locked(move |endpoint| {
            if endpoint == gateway.origin_untracked().as_str() {
                lock.learn(&gateway.origin_untracked(), LockAnswer::Locked);
            }
        });
        lock
    }

    /// Whether the device has a passcode, so the app keeps nothing it shows and sends its unlock.
    pub(crate) fn has_passcode(self) -> bool {
        self.marker.with(Option::is_some)
    }

    pub(crate) fn has_passcode_untracked(self) -> bool {
        self.marker.with_untracked(Option::is_some)
    }

    fn locked(self) -> bool {
        self.marker.with(Option::is_some) && !self.unlocked.get()
    }

    /// Learns the lock the box at `origin` reported, which moves it only for the box the app
    /// calls.
    pub(crate) fn learn(self, origin: &ConnectionOrigin, answer: LockAnswer) {
        if *origin != self.gateway.origin_untracked() {
            return;
        }
        let marker = self.marker.try_get_untracked().flatten();
        match lock_change(marker, answer) {
            LockChange::Keep => {}
            LockChange::Mark => self.mark(),
            LockChange::Lock => {
                self.mark();
                self.relock();
            }
            LockChange::Forget => {
                passcode_marker::forget();
                self.marker.try_set(None);
                self.relock();
            }
        }
    }

    fn mark(self) {
        if self.marker.with_untracked(Option::is_some) {
            return;
        }
        let marker = PasscodeMarker {
            set_at: wall_clock::now(),
        };
        passcode_marker::keep(marker);
        passcode_marker::forget_saved_workspace();
        self.marker.try_set(Some(marker));
        end_push_subscription();
    }

    /// Forgets this tab's unlock, which shows the lock screen on a marked device.
    fn relock(self) {
        kept_unlock::forget();
        self.gateway.set_unlock(None);
        self.unlocked.try_set(false);
    }

    /// Keeps `unlock`, which the box at `origin` gave, and calls that box with it.
    fn unlocked_by(self, origin: &ConnectionOrigin, unlock: &DeviceUnlock) {
        kept_unlock::keep(unlock);
        self.gateway.set_unlock(Some(&unlock.token));
        if *origin != self.gateway.origin_untracked() {
            self.gateway
                .move_to(origin, self.gateway.known_machine(origin));
        }
        self.unlocked.try_set(true);
    }

    /// The boxes an unlock tries, in [`unlock::unlock_order`].
    fn unlock_order(self) -> Vec<ConnectionOrigin> {
        unlock::unlock_order(
            self.gateway.origin_untracked(),
            self.gateway.page(),
            self.gateway
                .boxes_untracked()
                .iter()
                .map(|known| known.origin.clone()),
        )
    }

    /// Keeps this tab's unlock while it is usable now, and forgets it otherwise.
    fn apply_kept_unlock(self) {
        let unlock = kept_unlock::load();
        if kept_unlock::is_usable(wall_clock::now(), unlock.as_ref(), kept_unlock::hidden_at()) {
            kept_unlock::note_shown();
            self.gateway
                .set_unlock(unlock.as_ref().map(|unlock| &unlock.token));
            self.unlocked.try_set(true);
        } else {
            self.relock();
        }
    }

    fn follow_visibility(self) {
        let _ = use_event_listener(document(), leptos::ev::visibilitychange, move |_| {
            if document().hidden() {
                self.hidden();
            } else {
                self.shown();
            }
        });
        let _ = use_event_listener(window(), leptos::ev::pagehide, move |_| self.hidden());
        let _ = use_event_listener(window(), leptos::ev::pageshow, move |_| {
            if !document().hidden() {
                self.shown();
            }
        });
    }

    fn hidden(self) {
        if self.unlocked.get_untracked() {
            kept_unlock::note_hidden(wall_clock::now());
        }
    }

    fn shown(self) {
        if self.unlocked.get_untracked() {
            self.apply_kept_unlock();
        }
    }
}

/// Ends the push subscription this browser made before the device had a passcode, whose
/// notifications would show on the locked screen; a box refuses a new one.
fn end_push_subscription() {
    leptos::task::spawn_local(async {
        if let Err(error) = push_device::unsubscribe_without_box().await
            && error != PushDeviceError::Unsupported
        {
            log_warning(
                "ending the push subscription of a device with a passcode",
                error,
            );
        }
    });
}

/// Shows the app, built by `children`, unless the device has a passcode and this tab holds no
/// usable unlock, when it shows the lock screen instead; nothing of the app runs behind it.
#[component]
pub(crate) fn DeviceLockGate(gateway: Gateway, children: ChildrenFn) -> impl IntoView {
    let lock = DeviceLock::start(gateway);
    lock.follow_visibility();
    provide_context(lock);
    view! {
        <Show when=move || !lock.locked() fallback=move || view! { <LockScreen lock /> }>
            {children()}
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + second).unwrap()
    }

    fn marked_at(second: i64) -> PasscodeMarker {
        PasscodeMarker { set_at: at(second) }
    }

    #[test]
    fn a_locked_answer_locks_whether_or_not_the_device_was_marked() {
        assert_eq!(lock_change(None, LockAnswer::Locked), LockChange::Lock);
        assert_eq!(
            lock_change(Some(marked_at(0)), LockAnswer::Locked),
            LockChange::Lock
        );
    }

    #[test]
    fn an_unlocked_answer_marks_an_unmarked_device() {
        assert_eq!(lock_change(None, LockAnswer::Unlocked), LockChange::Mark);
        assert_eq!(
            lock_change(Some(marked_at(0)), LockAnswer::Unlocked),
            LockChange::Keep
        );
    }

    #[test]
    fn only_a_clear_newer_than_the_marker_forgets_it() {
        let cleared = |second| LockAnswer::NotRequired {
            cleared_at: Some(at(second)),
        };
        assert_eq!(
            lock_change(Some(marked_at(0)), cleared(1)),
            LockChange::Forget
        );
        assert_eq!(
            lock_change(Some(marked_at(0)), cleared(0)),
            LockChange::Keep
        );
        assert_eq!(
            lock_change(Some(marked_at(0)), cleared(-1)),
            LockChange::Keep
        );
        assert_eq!(
            lock_change(
                Some(marked_at(0)),
                LockAnswer::NotRequired { cleared_at: None }
            ),
            LockChange::Keep
        );
        assert_eq!(
            lock_change(Some(marked_at(0)), LockAnswer::Unknown),
            LockChange::Keep
        );
        assert_eq!(lock_change(None, cleared(1)), LockChange::Keep);
    }

    #[test]
    fn a_box_that_no_longer_recognizes_a_marked_device_forgets_it() {
        assert_eq!(
            lock_change(Some(marked_at(0)), LockAnswer::Unpaired),
            LockChange::Forget
        );
        assert_eq!(lock_change(None, LockAnswer::Unpaired), LockChange::Keep);
    }

    #[test]
    fn every_access_says_what_it_holds_of_the_lock() {
        let device = mimux_models::connections::PairedDeviceId::parse(
            "0123456789abcdef0123456789abcdef".to_owned(),
        )
        .unwrap();
        let machine = mimux_models::MachineName::try_new("tower".to_owned()).unwrap();
        let authenticated = |lock| ConnectionAuthenticationAccess::Authenticated {
            device: Some(device.clone()),
            machine: Some(machine.clone()),
            workspace_peers: Vec::new(),
            sleep_holds: mimux_models::sleep_hold::SleepHolds::default(),
            wake_relay: None,
            lock,
        };
        assert_eq!(
            LockAnswer::from_access(&ConnectionAuthenticationAccess::Locked {
                device: device.clone(),
                machine: machine.clone(),
                wake_relay: None,
            }),
            LockAnswer::Locked
        );
        assert_eq!(
            LockAnswer::from_access(&authenticated(Some(DeviceLockState::Unlocked))),
            LockAnswer::Unlocked
        );
        for cleared_at in [None, Some(at(5))] {
            assert_eq!(
                LockAnswer::from_access(&authenticated(Some(DeviceLockState::NotRequired {
                    cleared_at
                }))),
                LockAnswer::NotRequired { cleared_at }
            );
        }
        assert_eq!(
            LockAnswer::from_access(&authenticated(None)),
            LockAnswer::Unknown
        );
        assert_eq!(
            LockAnswer::from_access(&ConnectionAuthenticationAccess::Unauthenticated),
            LockAnswer::Unpaired
        );
    }
}
