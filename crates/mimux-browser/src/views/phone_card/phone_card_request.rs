//! Turning the phone card on or off, and the message for a request that did not.

use leptos_i18n::td_string;
use mimux_client::{MimuxClient, phone_card_request};
use mimux_i18n::{Locale, phone_card_error_message};
use mimux_models::phone_card::{
    PhoneCardBudget, PhoneCardFailure, PhoneCardKeyProblem, PhoneCardState,
};
use mimux_wire::pb::{self, TurnOffPhoneCardRequest, TurnOnPhoneCardRequest};

use crate::shared::grpc::{RequestError, report_request_error};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PhoneCardRequest {
    TurnOn,
    TurnOff,
}

impl PhoneCardRequest {
    /// What a tap asks for while the card is in `state`.
    pub(super) const fn from_state(state: PhoneCardState) -> Self {
        if state.is_on() {
            Self::TurnOff
        } else {
            Self::TurnOn
        }
    }

    pub(super) async fn send(self, client: &MimuxClient) -> Result<PhoneCardState, RequestError> {
        let mut phone_card = client.phone_card();
        let state = match self {
            Self::TurnOn => {
                phone_card
                    .turn_on_phone_card(phone_card_request(TurnOnPhoneCardRequest {}))
                    .await?
                    .into_inner()
                    .state
            }
            Self::TurnOff => {
                phone_card
                    .turn_off_phone_card(phone_card_request(TurnOffPhoneCardRequest {}))
                    .await?
                    .into_inner()
                    .state
            }
        };
        decode(state)
    }

    /// Why the request did not do all the owner asked, with the updates left this month where the
    /// answer or `known`, the state the stream last sent, tells them.
    pub(super) fn failure_message(
        self,
        locale: Locale,
        answer: &Result<PhoneCardState, RequestError>,
        known: Option<PhoneCardState>,
    ) -> Option<String> {
        let (failed, reason, budget) = match answer {
            Ok(PhoneCardState::Off {
                last_failure: Some(failure),
                budget,
            }) => (
                self.unfinished_text(locale),
                failure_text(locale, *failure).to_owned(),
                *budget,
            ),
            Ok(_) => return None,
            Err(error) => (
                self.unsent_text(locale),
                report_request_error(
                    "switching the phone card",
                    locale,
                    error,
                    phone_card_error_message,
                ),
                known.and_then(PhoneCardState::budget),
            ),
        };
        let mut message = format!("{failed} {reason}");
        if let Some(left) = budget.and_then(PhoneCardBudget::updates_left) {
            message.push(' ');
            message.push_str(&td_string!(locale, phone_card.updates_left, count = left));
        }
        Some(message)
    }

    /// The server answered, with the card off after a failure.
    fn unfinished_text(self, locale: Locale) -> &'static str {
        match self {
            Self::TurnOn => td_string!(locale, phone_card.turn_on_failed),
            Self::TurnOff => td_string!(locale, phone_card.end_failed),
        }
    }

    /// The call failed, so the card may be as it was.
    fn unsent_text(self, locale: Locale) -> &'static str {
        match self {
            Self::TurnOn => td_string!(locale, phone_card.turn_on_failed),
            Self::TurnOff => td_string!(locale, phone_card.turn_off_failed),
        }
    }
}

fn decode(state: Option<pb::PhoneCardState>) -> Result<PhoneCardState, RequestError> {
    state
        .and_then(|state| PhoneCardState::try_from(state).ok())
        .ok_or_else(RequestError::invalid_response)
}

fn failure_text(locale: Locale, failure: PhoneCardFailure) -> &'static str {
    match failure {
        PhoneCardFailure::Offline => td_string!(locale, phone_card.offline),
        PhoneCardFailure::Unavailable => td_string!(locale, phone_card.unavailable),
        PhoneCardFailure::RateLimited { .. } => td_string!(locale, phone_card.rate_limited),
        PhoneCardFailure::HourlyLimit { .. } => td_string!(locale, phone_card.hourly_limit),
        PhoneCardFailure::CardLimit => td_string!(locale, phone_card.card_limit),
        PhoneCardFailure::AccountUnreadable => {
            td_string!(locale, phone_card.account_unreadable)
        }
        PhoneCardFailure::QuotaSpent { .. } => td_string!(locale, phone_card.quota_spent),
        PhoneCardFailure::KeyRefused => td_string!(locale, phone_card.key_refused),
        PhoneCardFailure::Rejected => td_string!(locale, phone_card.rejected),
        PhoneCardFailure::CardGone => td_string!(locale, phone_card.card_gone),
        PhoneCardFailure::Key(problem) => match problem {
            PhoneCardKeyProblem::Missing => td_string!(locale, phone_card.key_missing),
            PhoneCardKeyProblem::Unreadable => td_string!(locale, phone_card.key_unreadable),
            PhoneCardKeyProblem::ReadableByOthers => {
                td_string!(locale, phone_card.key_readable_by_others)
            }
            PhoneCardKeyProblem::TooLarge => td_string!(locale, phone_card.key_too_large),
            PhoneCardKeyProblem::Empty => td_string!(locale, phone_card.key_empty),
            PhoneCardKeyProblem::Malformed => td_string!(locale, phone_card.key_malformed),
        },
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::AgentTime;
    use mimux_wire::pb::{ErrorDetail, ErrorReason};

    use super::*;

    fn on(left: u32) -> PhoneCardState {
        PhoneCardState::On {
            until: AgentTime::from_unix_micros(1),
            budget: limited(left),
            last_failure: None,
        }
    }

    fn off(
        last_failure: Option<PhoneCardFailure>,
        budget: Option<PhoneCardBudget>,
    ) -> PhoneCardState {
        PhoneCardState::Off {
            last_failure,
            budget,
        }
    }

    fn limited(left: u32) -> PhoneCardBudget {
        PhoneCardBudget::Limited {
            left,
            resets_at: None,
        }
    }

    fn message(
        request: PhoneCardRequest,
        answer: &Result<PhoneCardState, RequestError>,
        known: Option<PhoneCardState>,
    ) -> Option<String> {
        request.failure_message(Locale::en, answer, known)
    }

    #[test]
    fn a_tap_asks_for_the_other_state() {
        assert_eq!(
            PhoneCardRequest::from_state(on(9)),
            PhoneCardRequest::TurnOff
        );
        assert_eq!(
            PhoneCardRequest::from_state(off(Some(PhoneCardFailure::Offline), None)),
            PhoneCardRequest::TurnOn
        );
    }

    #[test]
    fn a_request_that_did_what_it_asked_has_no_message() {
        for (request, state) in [
            (PhoneCardRequest::TurnOn, on(9)),
            (PhoneCardRequest::TurnOff, off(None, Some(limited(9)))),
        ] {
            assert_eq!(message(request, &Ok(state), Some(on(9))), None);
        }
    }

    #[test]
    fn a_card_left_off_by_a_failure_tells_the_reason_and_the_updates_left() {
        let refused = Some(PhoneCardFailure::KeyRefused);
        assert_eq!(
            message(
                PhoneCardRequest::TurnOn,
                &Ok(off(refused, Some(limited(1)))),
                None,
            )
            .as_deref(),
            Some(
                "Couldn't show the phone card. The card service refused the key. \
                 1 update left this month."
            )
        );
        for budget in [None, Some(PhoneCardBudget::Unlimited)] {
            assert_eq!(
                message(PhoneCardRequest::TurnOn, &Ok(off(refused, budget)), None).as_deref(),
                Some("Couldn't show the phone card. The card service refused the key.")
            );
        }
        assert_eq!(
            message(
                PhoneCardRequest::TurnOff,
                &Ok(off(Some(PhoneCardFailure::Offline), Some(limited(40)))),
                None,
            )
            .as_deref(),
            Some(
                "The card may stay on the phone for a while. The card service could not be \
                 reached. 40 updates left this month."
            )
        );
    }

    #[test]
    fn a_failed_call_tells_the_updates_the_stream_last_sent() {
        assert_eq!(
            message(
                PhoneCardRequest::TurnOff,
                &Err(RequestError::Timeout),
                Some(on(231)),
            )
            .as_deref(),
            Some(
                "Couldn't turn off the phone card. The request timed out. Try again. \
                 231 updates left this month."
            )
        );
        let unconfigured = RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: ErrorReason::PhoneCardUnconfigured.into(),
                ..ErrorDetail::default()
            }),
        };
        assert_eq!(
            message(PhoneCardRequest::TurnOn, &Err(unconfigured), None).as_deref(),
            Some(
                "Couldn't show the phone card. This computer holds no key for it \
                 (see [phone_card] key_file in its config.toml)."
            )
        );
    }

    #[test]
    fn an_answer_without_its_state_is_invalid() {
        assert_eq!(decode(None), Err(RequestError::InvalidResponse));
    }
}
