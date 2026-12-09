//! `mimux phone-card`: the card on the owner's phone that shows what agents need.

use std::fmt::Write as _;

use clap::{Args, Subcommand};
use jiff::{Timestamp, tz::TimeZone};
use mimux_client::{phone_card_request, request};
use mimux_models::{
    agents::AgentTime,
    connections::ConfiguredServerPort,
    phone_card::{PhoneCardBudget, PhoneCardFailure, PhoneCardState},
};
use mimux_wire::pb;
use serde::Serialize;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

const SCHEMA_VERSION: u8 = 1;

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    /// Emit a versioned JSON report of the resulting state.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show the card on the phone for up to 2 hours.
    On,
    /// Take the card off the phone.
    Off,
    /// Report whether the card shows, until when, the updates left, and the last failure.
    Status,
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let mut phone_card = rpc::connect(port).await?.phone_card();
    let (state, code) = match arguments.command {
        Command::On => {
            let response = phone_card
                .turn_on_phone_card(phone_card_request(pb::TurnOnPhoneCardRequest {}))
                .await;
            let state = decode(
                response
                    .map_err(|status| rpc::error(&status))?
                    .into_inner()
                    .state,
            )?;
            (state, turned_on_code(state))
        }
        Command::Off => {
            let response = phone_card
                .turn_off_phone_card(phone_card_request(pb::TurnOffPhoneCardRequest {}))
                .await;
            let state = decode(
                response
                    .map_err(|status| rpc::error(&status))?
                    .into_inner()
                    .state,
            )?;
            (state, ExitCode::Success)
        }
        Command::Status => {
            let response = phone_card
                .get_phone_card(request(pb::GetPhoneCardRequest {}))
                .await;
            let state = decode(
                response
                    .map_err(|status| rpc::error(&status))?
                    .into_inner()
                    .state,
            )?;
            (state, ExitCode::Success)
        }
    };
    if arguments.json {
        Outcome::json(code, &PhoneCardReport::new(state))
    } else {
        Ok(Outcome::stdout(
            code,
            state_text(state, &TimeZone::system()),
        ))
    }
}

fn decode(state: Option<pb::PhoneCardState>) -> Result<PhoneCardState, Error> {
    let state =
        state.ok_or_else(|| Error::Unexpected("Mimux omitted the phone card".to_owned()))?;
    PhoneCardState::try_from(state)
        .map_err(|error| Error::Unexpected(format!("Mimux sent an invalid phone card: {error}")))
}

const fn turned_on_code(state: PhoneCardState) -> ExitCode {
    if state.is_on() {
        ExitCode::Success
    } else {
        ExitCode::Unavailable
    }
}

fn state_text(state: PhoneCardState, zone: &TimeZone) -> String {
    let mut text = match state {
        PhoneCardState::Unconfigured => {
            "Phone card: not set up; the server's machine holds no key (see `[phone_card] key_file` \
             in its config.toml)"
                .to_owned()
        }
        PhoneCardState::Off { .. } => "Phone card: off".to_owned(),
        PhoneCardState::On { until, .. } => {
            format!("Phone card: on until {}", time_text(until, zone))
        }
    };
    match state.budget() {
        None => {}
        Some(PhoneCardBudget::Unlimited) => text.push_str("\nUpdates left: unlimited"),
        Some(PhoneCardBudget::Limited { left, resets_at }) => {
            let _ = write!(text, "\nUpdates left this month: {left}");
            if let Some(resets_at) = resets_at {
                let _ = write!(text, ", until {}", time_text(resets_at, zone));
            }
        }
    }
    if let Some(failure) = state.last_failure() {
        let _ = write!(text, "\nLast failure: {failure}");
    }
    text
}

fn time_text(at: AgentTime, zone: &TimeZone) -> String {
    Timestamp::from_microsecond(at.unix_micros()).map_or_else(
        |_| at.unix_micros().to_string(),
        |time| {
            time.to_zoned(zone.clone())
                .strftime("%Y-%m-%d %H:%M %Z")
                .to_string()
        },
    )
}

fn timestamp_text(at: AgentTime) -> String {
    Timestamp::from_microsecond(at.unix_micros())
        .map_or_else(|_| at.unix_micros().to_string(), |time| time.to_string())
}

#[derive(Serialize)]
struct PhoneCardReport {
    schema_version: u8,
    state: &'static str,
    until: Option<String>,
    updates: Option<UpdatesReport>,
    last_failure: Option<FailureReport>,
}

#[derive(Serialize)]
struct UpdatesReport {
    /// Null while the service caps none.
    left: Option<u32>,
    resets_at: Option<String>,
}

#[derive(Serialize)]
struct FailureReport {
    kind: &'static str,
    message: String,
}

impl PhoneCardReport {
    fn new(state: PhoneCardState) -> Self {
        let (name, until) = match state {
            PhoneCardState::Unconfigured => ("unconfigured", None),
            PhoneCardState::Off { .. } => ("off", None),
            PhoneCardState::On { until, .. } => ("on", Some(timestamp_text(until))),
        };
        Self {
            schema_version: SCHEMA_VERSION,
            state: name,
            until,
            updates: state.budget().map(|budget| match budget {
                PhoneCardBudget::Unlimited => UpdatesReport {
                    left: None,
                    resets_at: None,
                },
                PhoneCardBudget::Limited { left, resets_at } => UpdatesReport {
                    left: Some(left),
                    resets_at: resets_at.map(timestamp_text),
                },
            }),
            last_failure: state.last_failure().map(|failure| FailureReport {
                kind: failure_kind(failure),
                message: failure.to_string(),
            }),
        }
    }
}

const fn failure_kind(failure: PhoneCardFailure) -> &'static str {
    match failure {
        PhoneCardFailure::Offline => "offline",
        PhoneCardFailure::Unavailable => "unavailable",
        PhoneCardFailure::RateLimited { .. } => "rate_limited",
        PhoneCardFailure::HourlyLimit { .. } => "hourly_limit",
        PhoneCardFailure::QuotaSpent { .. } => "quota_spent",
        PhoneCardFailure::CardLimit => "card_limit",
        PhoneCardFailure::AccountUnreadable => "account_unreadable",
        PhoneCardFailure::KeyRefused => "key_refused",
        PhoneCardFailure::Rejected => "rejected",
        PhoneCardFailure::CardGone => "card_gone",
        PhoneCardFailure::Key(_) => "key_unusable",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const UNTIL: AgentTime = AgentTime::from_unix_micros(1_795_000_000_000_000);
    const RESETS_AT: AgentTime = AgentTime::from_unix_micros(1_796_083_200_000_000);

    fn on() -> PhoneCardState {
        PhoneCardState::On {
            until: UNTIL,
            budget: PhoneCardBudget::Limited {
                left: 231,
                resets_at: Some(RESETS_AT),
            },
            last_failure: Some(PhoneCardFailure::Offline),
        }
    }

    const FAILED: PhoneCardState = PhoneCardState::Off {
        last_failure: Some(PhoneCardFailure::KeyRefused),
        budget: None,
    };

    fn report(state: PhoneCardState) -> serde_json::Value {
        serde_json::to_value(PhoneCardReport::new(state)).unwrap()
    }

    #[test]
    fn text_tells_the_end_the_updates_left_and_the_last_failure() {
        assert_eq!(
            state_text(on(), &TimeZone::UTC),
            "Phone card: on until 2026-11-18 11:06 UTC\n\
             Updates left this month: 231, until 2026-12-01 00:00 UTC\n\
             Last failure: the card service could not be reached"
        );
        assert_eq!(
            state_text(FAILED, &TimeZone::UTC),
            "Phone card: off\nLast failure: the card service refused the key"
        );
        assert_eq!(
            state_text(PhoneCardState::Unconfigured, &TimeZone::UTC),
            "Phone card: not set up; the server's machine holds no key (see `[phone_card] key_file` \
             in its config.toml)"
        );
        let unlimited = PhoneCardState::Off {
            last_failure: None,
            budget: Some(PhoneCardBudget::Unlimited),
        };
        assert_eq!(
            state_text(unlimited, &TimeZone::UTC),
            "Phone card: off\nUpdates left: unlimited"
        );
    }

    #[test]
    fn json_reports_the_same_state() {
        assert_eq!(
            report(on()),
            json!({
                "schema_version": 1,
                "state": "on",
                "until": "2026-11-18T11:06:40Z",
                "updates": {"left": 231, "resets_at": "2026-12-01T00:00:00Z"},
                "last_failure": {
                    "kind": "offline",
                    "message": "the card service could not be reached",
                },
            })
        );
        assert_eq!(
            report(PhoneCardState::Unconfigured),
            json!({
                "schema_version": 1,
                "state": "unconfigured",
                "until": null,
                "updates": null,
                "last_failure": null,
            })
        );
    }

    #[test]
    fn turning_on_a_card_that_stays_off_exits_as_unavailable() {
        assert_eq!(turned_on_code(on()), ExitCode::Success);
        assert_eq!(turned_on_code(FAILED), ExitCode::Unavailable);
    }
}
