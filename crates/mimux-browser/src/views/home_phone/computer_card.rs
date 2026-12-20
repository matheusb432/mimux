//! What each of the home phone's computers shows, from the relay's last state advanced by the
//! time since it arrived, so a waking bar moves between the relay's answers.

use std::time::Duration;

use mimux_models::phone_relay::{
    PHONE_WAKE_DURATION_TYPICAL, PhoneComputerState, PhoneNetwork, PhoneWakeOutcome,
};
use mimux_transport::Millis;

/// The word a computer's card wears for its state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ComputerTag {
    Awake,
    AsleepOrOff,
    Checking,
    Unknown,
    Waking,
    DidntWake,
}

impl ComputerTag {
    /// Names the tag for styles and browser checks, independent of the displayed words.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Awake => "awake",
            Self::AsleepOrOff => "asleep",
            Self::Checking => "checking",
            Self::Unknown => "unknown",
            Self::Waking => "waking",
            Self::DidntWake => "didnt-wake",
        }
    }
}

/// What a computer's card offers beneath its name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ComputerOffer {
    /// It answers or the check is still running.
    Nothing,
    /// Wake, which the phone sends only from the home Wi-Fi.
    Wake { allowed: bool },
    /// A wake went out `elapsed` ago; `percent` of the usual wait has passed.
    Waking { elapsed: Duration, percent: u8 },
    /// It did not answer within `waited` of its wake; Wake sends another.
    Failed { waited: Duration, allowed: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ComputerCard {
    pub(crate) tag: ComputerTag,
    pub(crate) offer: ComputerOffer,
    /// How long it took to answer its last wake, while the relay still says so.
    pub(crate) woke_after: Option<Duration>,
}

impl ComputerCard {
    pub(super) fn waking(elapsed: Duration) -> Self {
        Self {
            tag: ComputerTag::Waking,
            offer: ComputerOffer::Waking {
                elapsed,
                percent: percent_of_usual_wait(elapsed),
            },
            woke_after: None,
        }
    }
}

/// The card at `now` of a computer in `state` on a phone on `network`, as the relay said at
/// `received_at`. A wake this page sent at `wake_sent_at`, after that state arrived, shows the
/// computer waking until the relay says otherwise; one sent before it is already in the state.
pub(crate) fn computer_card(
    state: PhoneComputerState,
    network: PhoneNetwork,
    received_at: Millis,
    wake_sent_at: Option<Millis>,
    now: Millis,
) -> ComputerCard {
    let allowed = network == PhoneNetwork::Home;
    let since_state = Duration::from_millis(now.saturating_sub(received_at));
    let wake_sent = wake_sent_at
        .filter(|sent_at| *sent_at >= received_at)
        .map(|sent_at| Duration::from_millis(now.saturating_sub(sent_at)));
    match (state, wake_sent) {
        (
            PhoneComputerState::Asleep
            | PhoneComputerState::Checking
            | PhoneComputerState::Unknown
            | PhoneComputerState::WakeFailed { .. },
            Some(sent),
        ) => ComputerCard::waking(sent),
        (PhoneComputerState::Waking { elapsed }, _) => {
            ComputerCard::waking(elapsed.saturating_add(since_state))
        }
        (PhoneComputerState::Awake, _) => ComputerCard {
            tag: ComputerTag::Awake,
            offer: ComputerOffer::Nothing,
            woke_after: None,
        },
        (PhoneComputerState::Woke { after }, _) => ComputerCard {
            tag: ComputerTag::Awake,
            offer: ComputerOffer::Nothing,
            woke_after: Some(after),
        },
        (PhoneComputerState::Asleep, None) => ComputerCard {
            tag: ComputerTag::AsleepOrOff,
            offer: ComputerOffer::Wake { allowed },
            woke_after: None,
        },
        (PhoneComputerState::Checking, None) => ComputerCard {
            tag: ComputerTag::Checking,
            offer: ComputerOffer::Nothing,
            woke_after: None,
        },
        (PhoneComputerState::Unknown, None) => ComputerCard {
            tag: ComputerTag::Unknown,
            offer: ComputerOffer::Wake { allowed },
            woke_after: None,
        },
        (PhoneComputerState::WakeFailed { waited }, None) => ComputerCard {
            tag: ComputerTag::DidntWake,
            offer: ComputerOffer::Failed { waited, allowed },
            woke_after: None,
        },
    }
}

pub(crate) fn percent_of_usual_wait(elapsed: Duration) -> u8 {
    let percent = elapsed.as_millis().saturating_mul(100) / PHONE_WAKE_DURATION_TYPICAL.as_millis();
    u8::try_from(percent.min(100)).unwrap_or(100)
}

/// What a card says after a wake this page asked for, other than one the phone sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WakeNotice {
    /// The phone is not on the home Wi-Fi, or cannot tell, so it sent nothing.
    Refused,
    NotAsleep,
    NoSuchComputer,
    TooMany {
        retry_after: Duration,
    },
    /// The phone did not answer the wake.
    Unanswered,
}

/// How long a card shows a notice after its answer arrived, but for Too many, which shows until
/// its wait ends.
const WAKE_NOTICE_SHOWN_MS: Millis = 10_000;

impl WakeNotice {
    /// The notice a card shows at `now` for one answered at `answered_at`: none once it is older
    /// than [`WAKE_NOTICE_SHOWN_MS`], and Too many with the wait still left, until none is.
    pub(crate) fn shown_at(self, answered_at: Millis, now: Millis) -> Option<Self> {
        let age = Duration::from_millis(now.saturating_sub(answered_at));
        match self {
            Self::TooMany { retry_after } => {
                let left = retry_after.saturating_sub(age);
                (!left.is_zero()).then_some(Self::TooMany { retry_after: left })
            }
            notice => (age < Duration::from_millis(WAKE_NOTICE_SHOWN_MS)).then_some(notice),
        }
    }

    /// What the card says after `outcome`; nothing once the phone sends the wake, since the card
    /// then shows it waking.
    pub(crate) const fn after(outcome: PhoneWakeOutcome) -> Option<Self> {
        match outcome {
            PhoneWakeOutcome::Sending => None,
            PhoneWakeOutcome::Refused => Some(Self::Refused),
            PhoneWakeOutcome::NotAsleep => Some(Self::NotAsleep),
            PhoneWakeOutcome::NoSuchComputer => Some(Self::NoSuchComputer),
            PhoneWakeOutcome::TooMany { retry_after } => Some(Self::TooMany { retry_after }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// When the relay's state arrived, by the page's clock.
    const RECEIVED_AT: Millis = 100_000;

    /// The card `since_state` seconds after the state arrived, with no wake from this page.
    fn card_after(
        state: PhoneComputerState,
        network: PhoneNetwork,
        since_state: u64,
    ) -> ComputerCard {
        computer_card(
            state,
            network,
            RECEIVED_AT,
            None,
            RECEIVED_AT + since_state * 1_000,
        )
    }

    #[test]
    fn a_check_in_progress_does_not_offer_to_wake_a_potentially_awake_computer() {
        let card = card_after(PhoneComputerState::Checking, PhoneNetwork::Home, 0);
        assert_eq!(card.tag, ComputerTag::Checking);
        assert_eq!(card.offer, ComputerOffer::Nothing);
    }

    #[test]
    fn an_asleep_or_unknown_computer_offers_wake_only_from_the_home_wifi() {
        for (state, tag) in [
            (PhoneComputerState::Asleep, ComputerTag::AsleepOrOff),
            (PhoneComputerState::Unknown, ComputerTag::Unknown),
        ] {
            assert_eq!(
                card_after(state, PhoneNetwork::Home, 1),
                ComputerCard {
                    tag,
                    offer: ComputerOffer::Wake { allowed: true },
                    woke_after: None,
                }
            );
            for network in [PhoneNetwork::Elsewhere, PhoneNetwork::Unknown] {
                assert_eq!(
                    card_after(state, network, 1).offer,
                    ComputerOffer::Wake { allowed: false }
                );
            }
        }
    }

    #[test]
    fn a_waking_bar_advances_from_the_state_by_the_time_since_it_arrived() {
        let card = card_after(
            PhoneComputerState::Waking {
                elapsed: seconds(10),
            },
            PhoneNetwork::Home,
            5,
        );
        assert_eq!(card.tag, ComputerTag::Waking);
        assert_eq!(
            card.offer,
            ComputerOffer::Waking {
                elapsed: seconds(15),
                percent: 50,
            }
        );
        assert_eq!(
            card_after(
                PhoneComputerState::Waking {
                    elapsed: seconds(50),
                },
                PhoneNetwork::Home,
                1,
            )
            .offer,
            ComputerOffer::Waking {
                elapsed: seconds(51),
                percent: 100,
            }
        );
    }

    #[test]
    fn a_wake_this_page_sent_after_the_state_shows_waking_until_the_relay_says_otherwise() {
        let sent_after_state = |state| {
            computer_card(
                state,
                PhoneNetwork::Home,
                RECEIVED_AT,
                Some(RECEIVED_AT + 1_000),
                RECEIVED_AT + 4_000,
            )
        };
        for state in [
            PhoneComputerState::Asleep,
            PhoneComputerState::Unknown,
            PhoneComputerState::WakeFailed {
                waited: seconds(180),
            },
        ] {
            assert_eq!(
                sent_after_state(state).offer,
                ComputerOffer::Waking {
                    elapsed: seconds(3),
                    percent: 10,
                },
                "{state:?}"
            );
        }
        assert_eq!(
            sent_after_state(PhoneComputerState::Awake).tag,
            ComputerTag::Awake
        );
        assert_eq!(
            computer_card(
                PhoneComputerState::Asleep,
                PhoneNetwork::Home,
                RECEIVED_AT,
                Some(RECEIVED_AT - 1),
                RECEIVED_AT + 4_000,
            )
            .tag,
            ComputerTag::AsleepOrOff,
            "a state that arrived after the wake already tells what came of it"
        );
    }

    #[test]
    fn a_computer_that_woke_says_how_long_it_took_and_one_that_did_not_offers_another_try() {
        assert_eq!(
            card_after(
                PhoneComputerState::Woke { after: seconds(24) },
                PhoneNetwork::Home,
                1,
            ),
            ComputerCard {
                tag: ComputerTag::Awake,
                offer: ComputerOffer::Nothing,
                woke_after: Some(seconds(24)),
            }
        );
        assert_eq!(
            card_after(
                PhoneComputerState::WakeFailed {
                    waited: seconds(180),
                },
                PhoneNetwork::Elsewhere,
                1,
            ),
            ComputerCard {
                tag: ComputerTag::DidntWake,
                offer: ComputerOffer::Failed {
                    waited: seconds(180),
                    allowed: false,
                },
                woke_after: None,
            }
        );
    }

    #[test]
    fn a_notice_fades_after_a_while_and_too_many_counts_its_wait_down() {
        const ANSWERED_AT: Millis = 50_000;
        let shown_after =
            |notice: WakeNotice, ms: Millis| notice.shown_at(ANSWERED_AT, ANSWERED_AT + ms);
        for notice in [
            WakeNotice::Refused,
            WakeNotice::NotAsleep,
            WakeNotice::NoSuchComputer,
            WakeNotice::Unanswered,
        ] {
            assert_eq!(shown_after(notice, 0), Some(notice));
            assert_eq!(shown_after(notice, WAKE_NOTICE_SHOWN_MS - 1), Some(notice));
            assert_eq!(
                shown_after(notice, WAKE_NOTICE_SHOWN_MS),
                None,
                "{notice:?}"
            );
        }
        let too_many = WakeNotice::TooMany {
            retry_after: seconds(20),
        };
        assert_eq!(
            shown_after(too_many, 15_000),
            Some(WakeNotice::TooMany {
                retry_after: seconds(5),
            })
        );
        assert_eq!(shown_after(too_many, 20_000), None);
    }

    #[test]
    fn every_outcome_but_sending_leaves_a_notice() {
        assert_eq!(WakeNotice::after(PhoneWakeOutcome::Sending), None);
        assert_eq!(
            WakeNotice::after(PhoneWakeOutcome::Refused),
            Some(WakeNotice::Refused)
        );
        assert_eq!(
            WakeNotice::after(PhoneWakeOutcome::NotAsleep),
            Some(WakeNotice::NotAsleep)
        );
        assert_eq!(
            WakeNotice::after(PhoneWakeOutcome::NoSuchComputer),
            Some(WakeNotice::NoSuchComputer)
        );
        assert_eq!(
            WakeNotice::after(PhoneWakeOutcome::TooMany {
                retry_after: seconds(20),
            }),
            Some(WakeNotice::TooMany {
                retry_after: seconds(20),
            })
        );
    }
}
