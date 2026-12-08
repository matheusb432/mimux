use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::connections::TailscaleUnavailableReason;
use mimux_wire::pb::{self, ErrorDetail, ErrorReason};

use crate::shared::grpc::{RequestError, report_request_error};

pub(crate) mod authentication_gate;
pub(crate) mod client_event_upload;
mod connection_log;
pub(crate) mod connection_status;
pub(crate) mod connection_status_indicator;
pub(crate) mod connection_status_mark;
mod connections_tour;
pub(crate) mod connections_view;
mod contract_reload;
pub(crate) mod device_credential;
pub(crate) mod device_lock;
pub(crate) mod gateway;
mod gateway_checks;
mod gateway_choice;
pub(crate) mod gateway_monitor;
pub(crate) mod host_wake;
pub(crate) mod host_wake_action;
pub(crate) mod page_start;
mod pair_device;
mod pairing_address;
mod pairing_code;
mod pasted_pairing;
mod remote_ssh_hosts;
mod saved_data_age;
mod secure_access_setup;
pub(crate) mod version_notice;
mod wake_relay;
pub(crate) mod workspace_boxes;
mod workspace_boxes_card;
pub(crate) mod workspace_boxes_list;

/// Logs a failed connection request under `context` and presents it in `locale`.
fn report_connection_error(context: &str, locale: Locale, error: &RequestError) -> String {
    report_request_error(context, locale, error, connection_api_error_message)
}

/// Presents a typed connection API failure without reading the server's diagnostic message.
fn connection_api_error_message(locale: Locale, error: &ErrorDetail) -> String {
    let message = match ErrorReason::try_from(error.reason).unwrap_or(ErrorReason::Unspecified) {
        ErrorReason::PairingInvalid => td_string!(locale, errors.api.connections.pairing_invalid),
        ErrorReason::PairingCapacityReached => {
            td_string!(locale, errors.api.connections.pairing_capacity_reached)
        }
        ErrorReason::PairingAttemptsExhausted => {
            td_string!(locale, errors.api.connections.pairing_attempts_exhausted)
        }
        ErrorReason::PairingOriginRequired => {
            td_string!(locale, errors.api.connections.pairing_origin_required)
        }
        ErrorReason::ConnectionAddressUnavailable => {
            td_string!(locale, errors.api.connections.address_unavailable)
        }
        ErrorReason::LanPortUnavailable => {
            td_string!(locale, errors.api.connections.lan_port_unavailable)
        }
        ErrorReason::LanEnabledOnAnotherPort => {
            td_string!(locale, errors.api.connections.lan_enabled_on_another_port)
        }
        ErrorReason::Busy => td_string!(locale, errors.api.connections.starting),
        ErrorReason::InvalidArgument => td_string!(locale, errors.client.invalid_request),
        ErrorReason::TailscaleConflict => {
            secure_access_setup::SecureAccessSetup::Conflict.summary(locale)
        }
        ErrorReason::TailscaleUnavailable => match tailscale_unavailable_reason(error) {
            Some(reason) => {
                secure_access_setup::SecureAccessSetup::from_reason(reason).summary(locale)
            }
            None => td_string!(locale, errors.api.connections.unexpected),
        },
        _ => td_string!(locale, errors.api.connections.unexpected),
    };
    message.to_owned()
}

fn tailscale_unavailable_reason(error: &ErrorDetail) -> Option<TailscaleUnavailableReason> {
    let reason =
        pb::TailscaleUnavailableReason::try_from(error.tailscale_unavailable_reason?).ok()?;
    TailscaleUnavailableReason::try_from(reason).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail(reason: ErrorReason) -> ErrorDetail {
        ErrorDetail {
            reason: reason.into(),
            ..ErrorDetail::default()
        }
    }

    #[test]
    fn tailscale_failures_select_setup_guidance_from_their_typed_reason() {
        let unavailable = |reason: pb::TailscaleUnavailableReason| ErrorDetail {
            tailscale_unavailable_reason: Some(reason.into()),
            ..detail(ErrorReason::TailscaleUnavailable)
        };
        for (error, setup) in [
            (
                unavailable(pb::TailscaleUnavailableReason::NotInstalled),
                secure_access_setup::SecureAccessSetup::Install,
            ),
            (
                unavailable(pb::TailscaleUnavailableReason::CommandTimedOut),
                secure_access_setup::SecureAccessSetup::Diagnose,
            ),
            (
                detail(ErrorReason::TailscaleConflict),
                secure_access_setup::SecureAccessSetup::Conflict,
            ),
        ] {
            for locale in [Locale::en, Locale::pt_BR] {
                assert_eq!(
                    connection_api_error_message(locale, &error),
                    setup.summary(locale)
                );
            }
        }
    }

    #[test]
    fn unknown_and_incomplete_connection_failures_use_the_generic_message() {
        let generic = connection_api_error_message(Locale::en, &detail(ErrorReason::Unexpected));
        for error in [
            detail(ErrorReason::Unspecified),
            detail(ErrorReason::TailscaleUnavailable),
            ErrorDetail {
                reason: 9_999,
                ..ErrorDetail::default()
            },
        ] {
            assert_eq!(connection_api_error_message(Locale::en, &error), generic);
        }
        assert_ne!(
            connection_api_error_message(Locale::en, &detail(ErrorReason::PairingInvalid)),
            generic
        );
    }
}
