//! The screen a device with a passcode shows while this tab holds no usable unlock.

use std::time::Duration;

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use leptos_use_interval_fn::use_interval_fn;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::connections::device_lock::DevicePasscode;
use mimux_ui_contracts::test_ids;

use super::{
    DeviceLock, LockAnswer,
    unlock::{UnlockOutcome, unlock},
};
use crate::{
    shared::{
        ui::{
            button::{Button, ButtonType, ButtonVariant},
            lucide_icon::LucideIcon,
            text_input::{TextInput, TextInputSurface},
        },
        view_transition::{self, SwitchAnimation},
    },
    views::{
        connections::gateway_checks::check_box_at, home_phone::home_phone_view::HomePhoneView,
    },
};

/// How often the lock screen checks the computers again while it shows.
const REACHABILITY_CHECK_INTERVAL_MS: u64 = 10_000;

/// Why the screen did not unlock, or what it knows about the computers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LockMessage {
    PasscodeInvalid,
    Wrong,
    TooMany { retry_after: Option<Duration> },
    Unreachable,
    NotSet,
}

impl LockMessage {
    const fn as_str(self) -> &'static str {
        match self {
            Self::PasscodeInvalid => "passcode-invalid",
            Self::Wrong => "wrong",
            Self::TooMany { .. } => "too-many",
            Self::Unreachable => "unreachable",
            Self::NotSet => "not-set",
        }
    }

    fn text(self, locale: Locale) -> String {
        match self {
            Self::PasscodeInvalid => td_string!(
                locale,
                device_lock.passcode_invalid,
                min = DevicePasscode::DIGITS_MIN,
                max = DevicePasscode::DIGITS_MAX
            ),
            Self::Wrong => td_string!(locale, device_lock.wrong).to_owned(),
            Self::TooMany {
                retry_after: Some(retry_after),
            } => td_string!(
                locale,
                device_lock.too_many,
                minutes = retry_after.as_secs().div_ceil(60).max(1)
            ),
            Self::TooMany { retry_after: None } => {
                td_string!(locale, device_lock.too_many_later).to_owned()
            }
            Self::Unreachable => td_string!(locale, device_lock.unreachable).to_owned(),
            Self::NotSet => td_string!(locale, device_lock.not_set).to_owned(),
        }
    }
}

/// Asks for the passcode, or shows the home phone's computers to wake one.
#[component]
pub(super) fn LockScreen(lock: DeviceLock) -> impl IntoView {
    on_cleanup(view_transition::cancel_switch);
    let waking = RwSignal::new(false);
    let open = Callback::new(move |()| {
        view_transition::switch_with(Some(SwitchAnimation::Push), move || {
            waking.try_set(true);
        });
    });
    let back = Callback::new(move |()| {
        view_transition::switch_with(Some(SwitchAnimation::Pop), move || {
            waking.try_set(false);
        });
    });
    let attempt = UnlockAttempt::start(lock);
    view! {
        <main id="app" class="device-lock-root" data-testid=test_ids::DEVICE_LOCK.value()>
            {move || {
                if waking.get() {
                    view! { <HomePhoneView on_back=back locked=true /> }.into_any()
                } else {
                    view! { <LockForm attempt on_wake=open /> }.into_any()
                }
            }}
        </main>
    }
}

/// The lock screen's unlock and what it knows of the computers, which last while it shows,
/// whether it asks for the passcode or shows the home phone.
#[derive(Clone, Copy)]
struct UnlockAttempt {
    lock: DeviceLock,
    pending: RwSignal<bool>,
    message: RwSignal<Option<LockMessage>>,
    checking: RwSignal<bool>,
}

impl UnlockAttempt {
    /// Checks the computers now and every [`REACHABILITY_CHECK_INTERVAL_MS`] while the screen
    /// shows.
    fn start(lock: DeviceLock) -> Self {
        let attempt = Self {
            lock,
            pending: RwSignal::new(false),
            message: RwSignal::new(None),
            checking: RwSignal::new(false),
        };
        attempt.check();
        let _ = use_interval_fn(move || attempt.check(), REACHABILITY_CHECK_INTERVAL_MS);
        attempt
    }

    fn check(self) {
        let busy = self.checking.try_get_untracked().unwrap_or(true)
            || self.pending.try_get_untracked().unwrap_or(true);
        if busy || document().hidden() {
            return;
        }
        self.checking.set(true);
        spawn_local(async move {
            let answered = check_reachability(self.lock).await;
            self.checking.try_set(false);
            self.message
                .try_update(|message| match (answered, *message) {
                    (false, None) => *message = Some(LockMessage::Unreachable),
                    (true, Some(LockMessage::Unreachable)) => *message = None,
                    _ => {}
                });
        });
    }

    /// Unlocks with `entered`, keeping the unlock a computer gives even when the passcode form has
    /// gone by the time it answers.
    fn submit(self, entered: String) {
        if self.pending.get_untracked() {
            return;
        }
        let Ok(entered) = DevicePasscode::parse(entered) else {
            self.message.set(Some(LockMessage::PasscodeInvalid));
            return;
        };
        self.pending.set(true);
        self.message.set(None);
        let order = self.lock.unlock_order();
        spawn_local(async move {
            let outcome = unlock(&order, &entered).await;
            if let UnlockOutcome::Unlocked { origin, unlock } = &outcome {
                self.lock.unlocked_by(origin, unlock);
            }
            self.pending.try_set(false);
            let message = match outcome {
                UnlockOutcome::Unlocked { .. } => return,
                UnlockOutcome::Wrong => LockMessage::Wrong,
                UnlockOutcome::TooMany { retry_after } => LockMessage::TooMany { retry_after },
                UnlockOutcome::Unreachable => LockMessage::Unreachable,
                UnlockOutcome::NotSet => LockMessage::NotSet,
            };
            self.message.try_set(Some(message));
            if message == LockMessage::NotSet {
                self.check();
            }
        });
    }
}

#[component]
fn LockForm(attempt: UnlockAttempt, on_wake: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let passcode = RwSignal::new(String::new());
    let pending = attempt.pending;
    let message = attempt.message;
    // Preserve the last line breaks until the space below Unlock has folded away.
    let feedback = Memo::new(move |previous: Option<&Option<LockMessage>>| {
        message.get().or_else(|| previous.copied().flatten())
    });
    view! {
        <section class="device-lock" aria-labelledby="device-lock-title">
            <span class="device-lock-mark" aria-hidden="true">
                <LucideIcon icon=icondata::LuLock size=28 />
            </span>
            <h1 id="device-lock-title" class="device-lock-title">
                {t_string!(i18n, device_lock.title)}
            </h1>
            <p class="device-lock-description">{t_string!(i18n, device_lock.description)}</p>
            <form
                class="device-lock-form"
                on:submit=move |event| {
                    event.prevent_default();
                    let entered = passcode.get_untracked();
                    if DevicePasscode::parse(entered.clone()).is_ok() {
                        passcode.set(String::new());
                    }
                    attempt.submit(entered);
                }
            >
                // A text field masked by its style, not a password field, so the browser's
                // password manager neither offers to save the passcode nor fills it in.
                <TextInput
                    value=passcode
                    on_input=Callback::new(move |value: String| {
                        passcode.set(value.chars().filter(char::is_ascii_digit).collect());
                    })
                    placeholder=String::new()
                    aria_label=t_string!(i18n, device_lock.passcode)
                    input_mode="numeric"
                    autocomplete="off"
                    max_length=DevicePasscode::DIGITS_MAX
                    surface=TextInputSurface::Raised
                    disabled=pending
                    autofocus=true
                    test_id=test_ids::DEVICE_LOCK_PASSCODE.value()
                />
                <Button
                    button_type=ButtonType::Submit
                    variant=ButtonVariant::Primary
                    loading=pending
                    test_id=test_ids::DEVICE_LOCK_UNLOCK.value()
                >
                    {t_string!(i18n, device_lock.unlock)}
                </Button>
            </form>
            <div
                class="device-lock-feedback"
                aria-hidden=move || message.with(Option::is_none).to_string()
            >
                <p
                    class="device-lock-message"
                    role="alert"
                    data-message=move || feedback.get().map(LockMessage::as_str)
                    data-testid=move || message.get().map(|_| test_ids::DEVICE_LOCK_MESSAGE.value())
                >
                    {move || feedback.get().map(|shown| shown.text(i18n.get_locale()))}
                </p>
            </div>
            <div class="device-lock-wake">
                <Button
                    variant=ButtonVariant::Secondary
                    test_id=test_ids::DEVICE_LOCK_WAKE_COMPUTER.value()
                    on_click=on_wake
                >
                    <LucideIcon icon=icondata::LuPower size=18 />
                    <span>{t_string!(i18n, device_lock.wake_computer)}</span>
                </Button>
            </div>
        </section>
    }
}

/// Checks the box the app calls, learning what it teaches and its lock, then the others until one
/// answers; whether any did. Its Locked answer changes nothing: the screen shows because the
/// device is locked, and a check that went out before an unlock would otherwise lock it again.
async fn check_reachability(lock: DeviceLock) -> bool {
    let order = lock.unlock_order();
    let Some((in_use, others)) = order.split_first() else {
        return false;
    };
    let check = check_box_at(in_use).await;
    if let Some(answer) = &check.answer {
        lock.gateway.learn_from_answer(
            in_use,
            answer.lock,
            answer.machine.as_ref(),
            &answer.peers,
            answer.wake_relay.as_ref(),
        );
    }
    if let Some(answer) = check.lock().filter(|answer| *answer != LockAnswer::Locked) {
        lock.learn(in_use, answer);
    }
    if check.probe.answered() {
        return true;
    }
    for origin in others {
        if check_box_at(origin).await.probe.answered() {
            return true;
        }
    }
    false
}
