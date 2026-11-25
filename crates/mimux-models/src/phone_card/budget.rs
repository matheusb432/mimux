use crate::agents::AgentTime;

/// Requests that may have reached the provider, each of which counts as one update.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct PhoneCardCalls(u32);

impl PhoneCardCalls {
    #[must_use]
    pub const fn new(calls: u32) -> Self {
        Self(calls)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// The card updates the provider still accepts this month.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneCardBudget {
    Unlimited,
    Limited {
        left: u32,
        resets_at: Option<AgentTime>,
    },
}

impl PhoneCardBudget {
    #[must_use]
    pub const fn from_usage(used: u32, limit: Option<u32>, resets_at: Option<AgentTime>) -> Self {
        match limit {
            Some(limit) => Self::Limited {
                left: limit.saturating_sub(used),
                resets_at,
            },
            None => Self::Unlimited,
        }
    }

    #[must_use]
    pub const fn after_calls(self, calls: PhoneCardCalls) -> Self {
        match self {
            Self::Unlimited => Self::Unlimited,
            Self::Limited { left, resets_at } => Self::Limited {
                left: left.saturating_sub(calls.get()),
                resets_at,
            },
        }
    }

    /// This budget as the provider tells it, lowered to what `counted` leaves of the same month:
    /// the provider may not have counted the latest calls yet.
    #[must_use]
    pub fn lowered_to_counted(self, counted: Option<Self>) -> Self {
        match (self, counted) {
            (
                Self::Limited { left, resets_at },
                Some(Self::Limited {
                    left: counted_left,
                    resets_at: counted_resets_at,
                }),
            ) if resets_at == counted_resets_at => Self::Limited {
                left: left.min(counted_left),
                resets_at,
            },
            _ => self,
        }
    }

    #[must_use]
    pub const fn resets_at(self) -> Option<AgentTime> {
        match self {
            Self::Unlimited => None,
            Self::Limited { resets_at, .. } => resets_at,
        }
    }

    /// The budget once the provider refused an update for lack of one.
    #[must_use]
    pub const fn spent(resets_at: Option<AgentTime>) -> Self {
        Self::Limited { left: 0, resets_at }
    }

    #[must_use]
    pub const fn updates_left(self) -> Option<u32> {
        match self {
            Self::Unlimited => None,
            Self::Limited { left, .. } => Some(left),
        }
    }
}
