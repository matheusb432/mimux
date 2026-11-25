use mimux_models::phone_card::{PhoneCard, PhoneCardBudget, PhoneCardCalls, PhoneCardFailure};
use thiserror::Error;

/// Shows the card on the owner's phone through a service that hosts it.
pub trait PhoneCardPublisher: Send + Sync + 'static {
    /// Whether a key file exists, usable or not.
    fn is_configured(&self) -> impl Future<Output = bool> + Send;

    /// The updates the service still accepts; reading them costs none.
    fn usage(&self) -> impl Future<Output = Result<PhoneCardBudget, PhoneCardPublishError>> + Send;

    /// Shows `card` on the phone, sending up to [`PHONE_CARD_START_REQUESTS`] requests.
    fn start(
        &self,
        card: &PhoneCard,
        attempts: PhoneCardAttempts,
    ) -> impl Future<Output = Result<PhoneCardCalls, PhoneCardPublishError>> + Send;

    /// Replaces what the started card shows.
    fn update(
        &self,
        card: &PhoneCard,
        attempts: PhoneCardAttempts,
    ) -> impl Future<Output = Result<PhoneCardCalls, PhoneCardPublishError>> + Send;

    /// Takes the card off the phone; a card already gone counts as ended.
    fn end(
        &self,
        attempts: PhoneCardAttempts,
    ) -> impl Future<Output = Result<PhoneCardCalls, PhoneCardPublishError>> + Send;
}

/// The requests a start sends when each succeeds at once.
pub const PHONE_CARD_START_REQUESTS: u32 = 2;

/// How often one request may be sent before its failure stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhoneCardAttempts(u32);

impl PhoneCardAttempts {
    const COUNT_MAX: u32 = 3;
    pub const MAX: Self = Self(Self::COUNT_MAX);

    /// Up to [`Self::MAX`] of `affordable`, or `None` when it affords no attempt.
    #[must_use]
    pub fn from_affordable(affordable: u32) -> Option<Self> {
        (affordable > 0).then(|| Self(affordable.min(Self::COUNT_MAX)))
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Error)]
#[error("{failure}: {detail:#}")]
pub struct PhoneCardPublishError {
    pub failure: PhoneCardFailure,
    /// The requests that may have counted before it failed.
    pub calls: PhoneCardCalls,
    /// Whether the phone may show what one of them asked for.
    pub may_have_applied: bool,
    pub detail: anyhow::Error,
}
