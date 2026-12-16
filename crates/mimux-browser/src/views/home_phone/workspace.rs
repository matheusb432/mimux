//! Combine live workspace answers with the phone's checks. A relay-only screen on the
//! device lock never reads the workspace.

use leptos::prelude::*;
use mimux_models::{
    RemoteHost, RemoteHostListing, RemoteHostTime, RemoteHostUnavailableCause, RemoteHostWake,
    RemoteHostWakeProgress, phone_computer_list::PhoneComputerName,
};

use super::computer_card::{ComputerCard, ComputerOffer, ComputerTag};
use crate::{
    shared::snapshot_store::SnapshotStore,
    views::{
        connections::{
            authentication_gate::ConnectionSession, connection_status::AuthenticationState,
            gateway::Gateway, gateway_monitor::GatewayReachabilityStatus, host_wake::HostWakes,
        },
        terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum WorkspaceState {
    Awake,
    Away {
        host: RemoteHost,
        cause: RemoteHostUnavailableCause,
        wake: RemoteHostWake,
        progress: Option<RemoteHostWakeProgress>,
    },
}

pub(super) type WorkspaceComputers = Memo<Vec<(PhoneComputerName, WorkspaceState)>>;

pub(super) fn workspace_computers(locked: bool) -> WorkspaceComputers {
    if locked {
        return Memo::new(|_| Vec::new());
    }
    let gateway = expect_context::<Gateway>();
    let session = expect_context::<ConnectionSession>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let wakes = expect_context::<HostWakes>();
    let reachability = expect_context::<GatewayReachabilityStatus>();
    if session.state.get_untracked() == AuthenticationState::Paired {
        reachability.check_now();
    }
    let saved = expect_context::<SnapshotStore>().showing_saved_data();
    Memo::new(move |_| {
        if session.state.get() != AuthenticationState::Paired {
            return Vec::new();
        }
        let mut computers = Vec::new();
        let machine = gateway.machine();
        if let Some(host) = machine.host() {
            computers.push((PhoneComputerName::from(host), WorkspaceState::Awake));
        }
        if saved.get() {
            return computers;
        }
        let announcement = reachability.announced.get().map(|notice| {
            (
                gateway.known_machine(&notice.origin),
                notice.down.down.cause(),
            )
        });
        for listed in available.remote_hosts() {
            let name = PhoneComputerName::from(&listed.host);
            if machine.runs(Some(&listed.host)) {
                continue;
            }
            let announced = announcement.as_ref().and_then(|(machine, cause)| {
                (machine.host() == Some(&listed.host)).then_some(*cause)
            });
            let state = match listed.listing {
                RemoteHostListing::Pending => continue,
                RemoteHostListing::Running(_)
                | RemoteHostListing::Unreachable {
                    cause: RemoteHostUnavailableCause::MimuxNotAnswering,
                    ..
                } => WorkspaceState::Awake,
                RemoteHostListing::Unreachable { cause, .. } => WorkspaceState::Away {
                    progress: wakes
                        .get_by_host(&listed.host)
                        .map(|request| request.progress),
                    cause: announced.filter(|_| !cause.is_announced()).unwrap_or(cause),
                    host: listed.host,
                    wake: listed.wake,
                },
            };
            computers.push((name, state));
        }
        computers
    })
}

/// The tag and action for one computer. A live answer suppresses Wake even during the
/// phone's first check. Keep a wake on the sender that began it.
pub(super) fn combined_card(
    workspace: Option<&WorkspaceState>,
    phone: Option<ComputerCard>,
    now: RemoteHostTime,
) -> Option<(ComputerCard, Option<RemoteHost>)> {
    let plain = |tag| ComputerCard {
        tag,
        offer: ComputerOffer::Nothing,
        woke_after: None,
    };
    if let Some(card) = phone
        && card.tag == ComputerTag::Awake
    {
        return Some((card, None));
    }
    let Some(workspace) = workspace else {
        return phone.map(|card| (card, None));
    };
    let WorkspaceState::Away {
        host,
        cause,
        wake,
        progress,
    } = workspace
    else {
        return Some((plain(ComputerTag::Awake), None));
    };
    if let Some(card) = phone
        && card.tag == ComputerTag::Waking
    {
        return Some((card, None));
    }
    if let Some(elapsed) = progress.and_then(|progress| progress.waited(now)) {
        return Some((ComputerCard::waking(elapsed), None));
    }
    if let Some(card) = phone
        && !progress.is_some_and(RemoteHostWakeProgress::is_pending)
        && (*wake != RemoteHostWake::Ready
            || matches!(
                progress,
                Some(RemoteHostWakeProgress::Failed | RemoteHostWakeProgress::Refused(_))
            ))
        && matches!(
            card.offer,
            ComputerOffer::Wake { allowed: true } | ComputerOffer::Failed { allowed: true, .. }
        )
    {
        return Some((card, None));
    }
    let tag = match cause {
        RemoteHostUnavailableCause::AsleepOrOff
        | RemoteHostUnavailableCause::WentToSleep { .. }
        | RemoteHostUnavailableCause::ShutDown { .. } => ComputerTag::AsleepOrOff,
        _ => phone.map_or(ComputerTag::Unknown, |card| card.tag),
    };
    Some((plain(tag), Some(host.clone())))
}

#[cfg(test)]
mod tests {
    use mimux_models::phone_relay::{PhoneComputerState, PhoneNetwork};

    use super::*;
    use crate::views::home_phone::computer_card::computer_card;

    const NOW: RemoteHostTime = RemoteHostTime::from_unix_millis(1_000);

    #[test]
    fn a_live_answer_suppresses_wake_from_a_stale_or_initial_phone_state() {
        for state in [
            PhoneComputerState::Unknown,
            PhoneComputerState::Asleep,
            PhoneComputerState::Checking,
        ] {
            let phone = computer_card(state, PhoneNetwork::Home, 0, None, 0);
            assert_eq!(
                combined_card(Some(&WorkspaceState::Awake), Some(phone), NOW),
                Some((
                    ComputerCard {
                        tag: ComputerTag::Awake,
                        offer: ComputerOffer::Nothing,
                        woke_after: None
                    },
                    None,
                ))
            );
        }
    }

    #[test]
    fn one_sender_is_chosen_and_the_phone_can_take_over_when_the_server_cannot_send()
    -> anyhow::Result<()> {
        let host = RemoteHost::try_new("desk".to_owned())?;
        let away = |wake| WorkspaceState::Away {
            host: host.clone(),
            cause: RemoteHostUnavailableCause::AsleepOrOff,
            wake,
            progress: None,
        };
        let phone = computer_card(PhoneComputerState::Asleep, PhoneNetwork::Home, 0, None, 0);
        let server = away(RemoteHostWake::Ready);
        assert_eq!(
            combined_card(Some(&server), Some(phone), NOW),
            combined_card(Some(&server), None, NOW)
        );
        let refused = away(RemoteHostWake::Refused(
            mimux_models::RemoteHostWakeRefusal::Unconfigured,
        ));
        assert_eq!(
            combined_card(Some(&refused), Some(phone), NOW),
            Some((phone, None))
        );
        Ok(())
    }
}
