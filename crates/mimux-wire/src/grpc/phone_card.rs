use std::time::Duration;

use mimux_models::{
    agents::AgentTime,
    phone_card::{PhoneCardBudget, PhoneCardFailure, PhoneCardKeyProblem, PhoneCardState},
};

use super::DecodeModelError;
use crate::pb;

impl From<PhoneCardState> for pb::PhoneCardState {
    fn from(state: PhoneCardState) -> Self {
        use pb::phone_card_state::State;

        let state = match state {
            PhoneCardState::Unconfigured => State::Unconfigured(pb::PhoneCardUnconfigured {}),
            PhoneCardState::Off {
                last_failure,
                budget,
            } => State::Off(pb::PhoneCardOff {
                last_failure: last_failure.map(Into::into),
                budget: budget.map(Into::into),
            }),
            PhoneCardState::On {
                until,
                budget,
                last_failure,
            } => State::On(pb::PhoneCardOn {
                until_unix_micros: until.unix_micros(),
                budget: Some(budget.into()),
                last_failure: last_failure.map(Into::into),
            }),
        };
        Self { state: Some(state) }
    }
}

impl TryFrom<pb::PhoneCardState> for PhoneCardState {
    type Error = DecodeModelError;

    fn try_from(state: pb::PhoneCardState) -> Result<Self, Self::Error> {
        use pb::phone_card_state::State;

        match state.state.ok_or(DecodeModelError::MissingField("state"))? {
            State::Unconfigured(pb::PhoneCardUnconfigured {}) => Ok(Self::Unconfigured),
            State::Off(off) => Ok(Self::Off {
                last_failure: off.last_failure.map(Into::into),
                budget: off.budget.map(Into::into),
            }),
            State::On(on) => Ok(Self::On {
                until: AgentTime::from_unix_micros(on.until_unix_micros),
                budget: on
                    .budget
                    .ok_or(DecodeModelError::MissingField("budget"))?
                    .into(),
                last_failure: on.last_failure.map(Into::into),
            }),
        }
    }
}

impl From<PhoneCardBudget> for pb::PhoneCardBudget {
    fn from(budget: PhoneCardBudget) -> Self {
        match budget {
            PhoneCardBudget::Unlimited => Self::default(),
            PhoneCardBudget::Limited { left, resets_at } => Self {
                updates_left: Some(left),
                resets_at_unix_micros: resets_at.map(AgentTime::unix_micros),
            },
        }
    }
}

impl From<pb::PhoneCardBudget> for PhoneCardBudget {
    fn from(budget: pb::PhoneCardBudget) -> Self {
        match budget.updates_left {
            None => Self::Unlimited,
            Some(left) => Self::Limited {
                left,
                resets_at: budget
                    .resets_at_unix_micros
                    .map(AgentTime::from_unix_micros),
            },
        }
    }
}

impl From<PhoneCardFailure> for pb::PhoneCardFailure {
    fn from(failure: PhoneCardFailure) -> Self {
        let mut retry_after_seconds = None;
        let mut resets_at_unix_micros = None;
        let kind = match failure {
            PhoneCardFailure::Offline => pb::PhoneCardFailureKind::Offline,
            PhoneCardFailure::Unavailable => pb::PhoneCardFailureKind::Unavailable,
            PhoneCardFailure::RateLimited { retry_after } => {
                retry_after_seconds = retry_after.map(|wait| wait.as_secs());
                pb::PhoneCardFailureKind::RateLimited
            }
            PhoneCardFailure::HourlyLimit { retry_after } => {
                retry_after_seconds = Some(retry_after.as_secs());
                pb::PhoneCardFailureKind::HourlyLimit
            }
            PhoneCardFailure::CardLimit => pb::PhoneCardFailureKind::CardLimit,
            PhoneCardFailure::AccountUnreadable => pb::PhoneCardFailureKind::AccountUnreadable,
            PhoneCardFailure::QuotaSpent { resets_at } => {
                resets_at_unix_micros = resets_at.map(AgentTime::unix_micros);
                pb::PhoneCardFailureKind::QuotaSpent
            }
            PhoneCardFailure::KeyRefused => pb::PhoneCardFailureKind::KeyRefused,
            PhoneCardFailure::Rejected => pb::PhoneCardFailureKind::Rejected,
            PhoneCardFailure::CardGone => pb::PhoneCardFailureKind::CardGone,
            PhoneCardFailure::Key(PhoneCardKeyProblem::Missing) => {
                pb::PhoneCardFailureKind::KeyMissing
            }
            PhoneCardFailure::Key(PhoneCardKeyProblem::Unreadable) => {
                pb::PhoneCardFailureKind::KeyUnreadable
            }
            PhoneCardFailure::Key(PhoneCardKeyProblem::ReadableByOthers) => {
                pb::PhoneCardFailureKind::KeyReadableByOthers
            }
            PhoneCardFailure::Key(PhoneCardKeyProblem::TooLarge) => {
                pb::PhoneCardFailureKind::KeyTooLarge
            }
            PhoneCardFailure::Key(PhoneCardKeyProblem::Empty) => pb::PhoneCardFailureKind::KeyEmpty,
            PhoneCardFailure::Key(PhoneCardKeyProblem::Malformed) => {
                pb::PhoneCardFailureKind::KeyMalformed
            }
        };
        Self {
            kind: kind.into(),
            retry_after_seconds,
            resets_at_unix_micros,
        }
    }
}

/// A kind a newer server added reads as unavailable.
impl From<pb::PhoneCardFailure> for PhoneCardFailure {
    fn from(failure: pb::PhoneCardFailure) -> Self {
        match pb::PhoneCardFailureKind::try_from(failure.kind)
            .unwrap_or(pb::PhoneCardFailureKind::Unspecified)
        {
            pb::PhoneCardFailureKind::Unspecified | pb::PhoneCardFailureKind::Unavailable => {
                Self::Unavailable
            }
            pb::PhoneCardFailureKind::Offline => Self::Offline,
            pb::PhoneCardFailureKind::RateLimited => Self::RateLimited {
                retry_after: failure.retry_after_seconds.map(Duration::from_secs),
            },
            pb::PhoneCardFailureKind::HourlyLimit => Self::HourlyLimit {
                retry_after: Duration::from_secs(failure.retry_after_seconds.unwrap_or_default()),
            },
            pb::PhoneCardFailureKind::CardLimit => Self::CardLimit,
            pb::PhoneCardFailureKind::AccountUnreadable => Self::AccountUnreadable,
            pb::PhoneCardFailureKind::QuotaSpent => Self::QuotaSpent {
                resets_at: failure
                    .resets_at_unix_micros
                    .map(AgentTime::from_unix_micros),
            },
            pb::PhoneCardFailureKind::KeyRefused => Self::KeyRefused,
            pb::PhoneCardFailureKind::Rejected => Self::Rejected,
            pb::PhoneCardFailureKind::CardGone => Self::CardGone,
            pb::PhoneCardFailureKind::KeyMissing => Self::Key(PhoneCardKeyProblem::Missing),
            pb::PhoneCardFailureKind::KeyUnreadable => Self::Key(PhoneCardKeyProblem::Unreadable),
            pb::PhoneCardFailureKind::KeyReadableByOthers => {
                Self::Key(PhoneCardKeyProblem::ReadableByOthers)
            }
            pb::PhoneCardFailureKind::KeyTooLarge => Self::Key(PhoneCardKeyProblem::TooLarge),
            pb::PhoneCardFailureKind::KeyEmpty => Self::Key(PhoneCardKeyProblem::Empty),
            pb::PhoneCardFailureKind::KeyMalformed => Self::Key(PhoneCardKeyProblem::Malformed),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn at(micros: i64) -> AgentTime {
        AgentTime::from_unix_micros(micros)
    }

    fn off(last_failure: PhoneCardFailure) -> PhoneCardState {
        PhoneCardState::Off {
            last_failure: Some(last_failure),
            budget: None,
        }
    }

    #[test]
    fn states_round_trip() {
        let failures = [
            PhoneCardFailure::Offline,
            PhoneCardFailure::Unavailable,
            PhoneCardFailure::RateLimited {
                retry_after: Some(Duration::from_secs(90)),
            },
            PhoneCardFailure::RateLimited { retry_after: None },
            PhoneCardFailure::HourlyLimit {
                retry_after: Duration::from_secs(90),
            },
            PhoneCardFailure::CardLimit,
            PhoneCardFailure::AccountUnreadable,
            PhoneCardFailure::QuotaSpent {
                resets_at: Some(at(5)),
            },
            PhoneCardFailure::KeyRefused,
            PhoneCardFailure::Rejected,
            PhoneCardFailure::CardGone,
            PhoneCardFailure::Key(PhoneCardKeyProblem::Missing),
            PhoneCardFailure::Key(PhoneCardKeyProblem::Unreadable),
            PhoneCardFailure::Key(PhoneCardKeyProblem::ReadableByOthers),
            PhoneCardFailure::Key(PhoneCardKeyProblem::TooLarge),
            PhoneCardFailure::Key(PhoneCardKeyProblem::Empty),
            PhoneCardFailure::Key(PhoneCardKeyProblem::Malformed),
        ];
        let states = failures.map(off).into_iter().chain([
            PhoneCardState::Unconfigured,
            PhoneCardState::Off {
                last_failure: None,
                budget: Some(PhoneCardBudget::Unlimited),
            },
            PhoneCardState::On {
                until: at(7),
                budget: PhoneCardBudget::Limited {
                    left: 0,
                    resets_at: Some(at(9)),
                },
                last_failure: Some(PhoneCardFailure::Offline),
            },
        ]);
        for state in states {
            let encoded = pb::PhoneCardState::from(state);
            assert_eq!(PhoneCardState::try_from(encoded), Ok(state));
        }
    }

    #[test]
    fn a_failure_kind_a_newer_server_added_reads_as_unavailable() {
        let failure = pb::PhoneCardFailure {
            kind: 999,
            ..pb::PhoneCardFailure::default()
        };
        assert_eq!(
            PhoneCardFailure::from(failure),
            PhoneCardFailure::Unavailable
        );
    }

    #[test]
    fn a_state_without_its_parts_is_refused() {
        use pb::phone_card_state::State;

        for state in [None, Some(State::On(pb::PhoneCardOn::default()))] {
            assert!(PhoneCardState::try_from(pb::PhoneCardState { state }).is_err());
        }
    }
}
