//! Unlocking the device with its passcode: the last box the app called checks it first, and
//! another box only when that one cannot answer or holds no passcode for the device.

use std::{ops::ControlFlow, time::Duration};

use mimux_client::request;
use mimux_models::connections::{
    ConnectionOrigin,
    device_lock::{DevicePasscode, DeviceUnlock},
};
use mimux_wire::pb::{self, ErrorReason};

use crate::{
    shared::grpc::RequestError,
    views::connections::{gateway::Gateway, gateway_choice::BOX_CHECK_TIMEOUT_MS},
};

/// What one box answered a passcode.
#[derive(Clone, Debug)]
pub(super) enum UnlockAnswer {
    Unlocked(DeviceUnlock),
    Wrong,
    TooMany {
        retry_after: Option<Duration>,
    },
    /// It holds no passcode for this device, does not recognize it, or predates passcodes.
    NotSet,
    Unreachable,
}

/// Why a box gave no unlock.
#[derive(Clone, Debug)]
enum UnlockFailure {
    /// The box predates passcodes, so it cannot check one.
    Unsupported,
    Request(RequestError),
}

impl UnlockAnswer {
    fn from_result(result: Result<pb::UnlockDeviceResponse, UnlockFailure>) -> Self {
        let failure = match result {
            Ok(response) => {
                return DeviceUnlock::try_from(response).map_or(Self::Unreachable, Self::Unlocked);
            }
            Err(UnlockFailure::Unsupported) => return Self::NotSet,
            Err(UnlockFailure::Request(failure)) => failure,
        };
        if failure.has_api_reason(ErrorReason::DevicePasscodeWrong) {
            return Self::Wrong;
        }
        if failure.has_api_reason(ErrorReason::DeviceUnlockAttemptsExhausted) {
            return Self::TooMany {
                retry_after: failure
                    .api_detail()
                    .and_then(|detail| detail.retry_after_seconds)
                    .map(|seconds| Duration::from_secs(u64::from(seconds))),
            };
        }
        if failure.has_api_reason(ErrorReason::DevicePasscodeNotSet)
            || failure == RequestError::Unauthenticated
            || failure.has_api_reason(ErrorReason::PairingInvalid)
        {
            return Self::NotSet;
        }
        Self::Unreachable
    }
}

/// How unlocking ended.
#[derive(Clone, Debug)]
pub(super) enum UnlockOutcome {
    Unlocked {
        origin: ConnectionOrigin,
        unlock: DeviceUnlock,
    },
    Wrong,
    TooMany {
        retry_after: Option<Duration>,
    },
    /// No box that answered holds a passcode for this device.
    NotSet,
    /// No box that could check the passcode answered.
    Unreachable,
}

/// The answers so far of an unlock that moves on through the boxes.
#[derive(Clone, Copy, Debug, Default)]
struct UnlockTally {
    unreachable: bool,
}

impl UnlockTally {
    /// Ends on any answer about the passcode itself, and moves on past a box that cannot check it.
    fn after(
        mut self,
        origin: &ConnectionOrigin,
        answer: UnlockAnswer,
    ) -> ControlFlow<UnlockOutcome, Self> {
        match answer {
            UnlockAnswer::Unlocked(unlock) => ControlFlow::Break(UnlockOutcome::Unlocked {
                origin: origin.clone(),
                unlock,
            }),
            UnlockAnswer::Wrong => ControlFlow::Break(UnlockOutcome::Wrong),
            UnlockAnswer::TooMany { retry_after } => {
                ControlFlow::Break(UnlockOutcome::TooMany { retry_after })
            }
            UnlockAnswer::NotSet => ControlFlow::Continue(self),
            UnlockAnswer::Unreachable => {
                self.unreachable = true;
                ControlFlow::Continue(self)
            }
        }
    }

    const fn finish(self) -> UnlockOutcome {
        if self.unreachable {
            UnlockOutcome::Unreachable
        } else {
            UnlockOutcome::NotSet
        }
    }
}

/// The boxes to try, in order: `in_use`, the one the app calls, then `page`'s, then the others
/// it knows, each once.
pub(super) fn unlock_order(
    in_use: ConnectionOrigin,
    page: ConnectionOrigin,
    known: impl IntoIterator<Item = ConnectionOrigin>,
) -> Vec<ConnectionOrigin> {
    let mut order = vec![in_use];
    for origin in std::iter::once(page).chain(known) {
        if !order.contains(&origin) {
            order.push(origin);
        }
    }
    order
}

/// Unlocks with `passcode` on the first box of `order` able to check it.
pub(super) async fn unlock(order: &[ConnectionOrigin], passcode: &DevicePasscode) -> UnlockOutcome {
    let mut tally = UnlockTally::default();
    for origin in order {
        let answer = UnlockAnswer::from_result(ask(origin, passcode).await);
        match tally.after(origin, answer) {
            ControlFlow::Break(outcome) => return outcome,
            ControlFlow::Continue(next) => tally = next,
        }
    }
    tally.finish()
}

async fn ask(
    origin: &ConnectionOrigin,
    passcode: &DevicePasscode,
) -> Result<pb::UnlockDeviceResponse, UnlockFailure> {
    let client =
        Gateway::client_for(origin).map_err(|_| UnlockFailure::Request(RequestError::Transport))?;
    let mut connections = client.connections();
    let operation = connections.unlock_device(request(pb::UnlockDeviceRequest {
        passcode: passcode.expose().to_owned(),
    }));
    let timeout = gloo_timers::future::TimeoutFuture::new(BOX_CHECK_TIMEOUT_MS);
    futures_util::pin_mut!(operation, timeout);
    match futures_util::future::select(operation, timeout).await {
        futures_util::future::Either::Left((Ok(response), _)) => Ok(response.into_inner()),
        futures_util::future::Either::Left((Err(status), _))
            if status.code() == tonic::Code::Unimplemented =>
        {
            Err(UnlockFailure::Unsupported)
        }
        futures_util::future::Either::Left((Err(status), _)) => {
            Err(UnlockFailure::Request(RequestError::from(status)))
        }
        futures_util::future::Either::Right(_) => {
            Err(UnlockFailure::Request(RequestError::Timeout))
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::device_lock::UnlockToken;
    use mimux_wire::pb::ErrorDetail;

    use super::*;

    fn origin(host: &str) -> ConnectionOrigin {
        ConnectionOrigin::parse(&format!("https://{host}.example")).unwrap()
    }

    fn refused(reason: ErrorReason, retry_after_seconds: Option<u32>) -> RequestError {
        RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: reason.into(),
                retry_after_seconds,
                ..ErrorDetail::default()
            }),
        }
    }

    fn settle(answers: Vec<(&str, UnlockAnswer)>) -> UnlockOutcome {
        let mut tally = UnlockTally::default();
        for (host, answer) in answers {
            match tally.after(&origin(host), answer) {
                ControlFlow::Break(outcome) => return outcome,
                ControlFlow::Continue(next) => tally = next,
            }
        }
        tally.finish()
    }

    #[test]
    fn answers_about_the_passcode_are_told_apart_from_boxes_that_cannot_check_it() {
        let answer = |result| UnlockAnswer::from_result(result);
        assert!(matches!(
            answer(Ok(pb::UnlockDeviceResponse {
                unlock_token: "unlock-token-fixture".to_owned(),
                expires_at_unix_seconds: 1_800_000_000,
            })),
            UnlockAnswer::Unlocked(_)
        ));
        assert!(matches!(
            answer(Err(UnlockFailure::Request(refused(
                ErrorReason::DevicePasscodeWrong,
                None
            )))),
            UnlockAnswer::Wrong
        ));
        assert!(matches!(
            answer(Err(UnlockFailure::Request(refused(ErrorReason::DeviceUnlockAttemptsExhausted, Some(600))))),
            UnlockAnswer::TooMany {
                retry_after: Some(retry_after)
            } if retry_after == Duration::from_secs(600)
        ));
        assert!(matches!(
            answer(Err(UnlockFailure::Request(refused(
                ErrorReason::DevicePasscodeNotSet,
                None
            )))),
            UnlockAnswer::NotSet
        ));
        assert!(matches!(
            answer(Err(UnlockFailure::Request(RequestError::Unauthenticated))),
            UnlockAnswer::NotSet
        ));
        assert!(matches!(
            answer(Err(UnlockFailure::Unsupported)),
            UnlockAnswer::NotSet
        ));
        for failure in [RequestError::Timeout, RequestError::Transport] {
            assert!(matches!(
                answer(Err(UnlockFailure::Request(failure))),
                UnlockAnswer::Unreachable
            ));
        }
        assert!(matches!(
            answer(Ok(pb::UnlockDeviceResponse {
                unlock_token: String::new(),
                expires_at_unix_seconds: 1_800_000_000,
            })),
            UnlockAnswer::Unreachable
        ));
    }

    #[test]
    fn unlocking_moves_on_only_past_boxes_that_cannot_check_the_passcode() {
        let unlock = DeviceUnlock {
            token: UnlockToken::parse("unlock-token-fixture".to_owned()).unwrap(),
            expires_at: jiff::Timestamp::from_second(1_800_000_000).unwrap(),
        };
        let outcome = settle(vec![
            ("tower", UnlockAnswer::Unreachable),
            ("gus", UnlockAnswer::NotSet),
            ("lab", UnlockAnswer::Unlocked(unlock)),
        ]);
        assert!(
            matches!(outcome, UnlockOutcome::Unlocked { origin: unlocked, .. } if unlocked == origin("lab"))
        );
        assert!(matches!(
            settle(vec![
                ("tower", UnlockAnswer::Wrong),
                ("gus", UnlockAnswer::NotSet)
            ]),
            UnlockOutcome::Wrong
        ));
        assert!(matches!(
            settle(vec![
                ("tower", UnlockAnswer::NotSet),
                ("gus", UnlockAnswer::TooMany { retry_after: None }),
            ]),
            UnlockOutcome::TooMany { retry_after: None }
        ));
    }

    #[test]
    fn an_unlock_tries_the_box_in_use_then_the_pages_then_the_others_each_once() {
        assert_eq!(
            unlock_order(
                origin("gus"),
                origin("tower"),
                [origin("tower"), origin("lab"), origin("gus")],
            ),
            [origin("gus"), origin("tower"), origin("lab")]
        );
        assert_eq!(
            unlock_order(origin("tower"), origin("tower"), []),
            [origin("tower")]
        );
    }

    #[test]
    fn an_unlock_no_box_could_check_says_why() {
        assert!(matches!(
            settle(vec![
                ("tower", UnlockAnswer::NotSet),
                ("gus", UnlockAnswer::Unreachable)
            ]),
            UnlockOutcome::Unreachable
        ));
        assert!(matches!(
            settle(vec![
                ("tower", UnlockAnswer::NotSet),
                ("gus", UnlockAnswer::NotSet)
            ]),
            UnlockOutcome::NotSet
        ));
        assert!(matches!(settle(Vec::new()), UnlockOutcome::NotSet));
    }
}
