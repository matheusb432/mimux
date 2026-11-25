use std::time::Duration;

use thiserror::Error;

use super::PhoneCardBudget;
use crate::agents::AgentTime;

/// Whether the card shows, as clients read it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneCardState {
    /// No key file, so the feature is hidden.
    Unconfigured,
    Off {
        /// Why the latest run ended early, never began, or could not be ended.
        last_failure: Option<PhoneCardFailure>,
        /// As the latest run left it.
        budget: Option<PhoneCardBudget>,
    },
    On {
        /// When it ends at the latest.
        until: AgentTime,
        budget: PhoneCardBudget,
        /// Why the latest update did not arrive, until one does.
        last_failure: Option<PhoneCardFailure>,
    },
}

impl PhoneCardState {
    #[must_use]
    pub const fn is_on(self) -> bool {
        matches!(self, Self::On { .. })
    }

    #[must_use]
    pub const fn last_failure(self) -> Option<PhoneCardFailure> {
        match self {
            Self::Unconfigured => None,
            Self::Off { last_failure, .. } | Self::On { last_failure, .. } => last_failure,
        }
    }

    #[must_use]
    pub const fn budget(self) -> Option<PhoneCardBudget> {
        match self {
            Self::Unconfigured => None,
            Self::Off { budget, .. } => budget,
            Self::On { budget, .. } => Some(budget),
        }
    }
}

/// Why the provider did not take a request.
#[derive(Clone, Copy, Debug, Error, Eq, Hash, PartialEq)]
pub enum PhoneCardFailure {
    #[error("the card service could not be reached")]
    Offline,
    #[error("the card service answered with an error")]
    Unavailable,
    #[error("the card service asked for fewer updates")]
    RateLimited { retry_after: Option<Duration> },
    #[error("the card was sent as often as the phone accepts within an hour")]
    HourlyLimit { retry_after: Duration },
    #[error("this month's card updates are used up")]
    QuotaSpent { resets_at: Option<AgentTime> },
    #[error("the card service refused the key")]
    KeyRefused,
    #[error("the card service refused the request")]
    Rejected,
    #[error("the card service holds as many cards as it allows")]
    CardLimit,
    #[error("the card service's answer about the account could not be read")]
    AccountUnreadable,
    #[error("the card no longer exists")]
    CardGone,
    #[error("{0}")]
    Key(PhoneCardKeyProblem),
}

impl PhoneCardFailure {
    /// Whether the same request may succeed later without the owner changing anything.
    #[must_use]
    pub const fn is_passing(self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Unavailable | Self::RateLimited { .. }
        )
    }
}

/// Why the key file holds no usable key.
#[derive(Clone, Copy, Debug, Error, Eq, Hash, PartialEq)]
pub enum PhoneCardKeyProblem {
    #[error("there is no key file")]
    Missing,
    #[error("the key file could not be read")]
    Unreadable,
    #[error("the key file is readable by other users; make it mode 600")]
    ReadableByOthers,
    #[error("the key file is too large to hold a key")]
    TooLarge,
    #[error("the key file is empty")]
    Empty,
    #[error("the key file holds characters a key cannot have")]
    Malformed,
}
