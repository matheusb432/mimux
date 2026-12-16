//! What the relay's sessions tell a page: the watch's state and a wake's outcome in the protocol's
//! terms.

use mimux_models::{
    phone_computer_list::{PhoneComputerKind, RepeatedPhoneComputerName},
    phone_relay::{
        self, PhoneComputerState, PhoneRelayComputer, PhoneRelayState, PhoneWakeOutcome,
    },
};

use crate::{
    home::{ComputerState, HomeState, PhoneNetwork},
    screens::ComputerKind,
    watch::WakeOutcome,
};

/// The state a page shows for `home`, refusing two computers of one name.
pub(super) fn relay_state(home: &HomeState) -> Result<PhoneRelayState, RepeatedPhoneComputerName> {
    PhoneRelayState::try_new(
        match home.network {
            PhoneNetwork::Home => phone_relay::PhoneNetwork::Home,
            PhoneNetwork::Elsewhere => phone_relay::PhoneNetwork::Elsewhere,
            PhoneNetwork::Unknown => phone_relay::PhoneNetwork::Unknown,
        },
        home.computers
            .iter()
            .map(|computer| PhoneRelayComputer {
                name: computer.name.clone(),
                kind: match computer.kind {
                    ComputerKind::Desktop => PhoneComputerKind::Desktop,
                    ComputerKind::Laptop => PhoneComputerKind::Laptop,
                },
                state: match computer.state {
                    ComputerState::Awake => PhoneComputerState::Awake,
                    ComputerState::Checking => PhoneComputerState::Checking,
                    ComputerState::Unknown => PhoneComputerState::Unknown,
                    ComputerState::Asleep { .. } => PhoneComputerState::Asleep,
                    ComputerState::Waking { elapsed } => PhoneComputerState::Waking { elapsed },
                    ComputerState::Woke { after } => PhoneComputerState::Woke { after },
                    ComputerState::WakeFailed { waited } => {
                        PhoneComputerState::WakeFailed { waited }
                    }
                },
            })
            .collect(),
    )
}

pub(super) const fn wake_outcome(outcome: WakeOutcome) -> PhoneWakeOutcome {
    match outcome {
        WakeOutcome::Sending => PhoneWakeOutcome::Sending,
        WakeOutcome::Refused => PhoneWakeOutcome::Refused,
        WakeOutcome::NotAsleep => PhoneWakeOutcome::NotAsleep,
        WakeOutcome::NoSuchComputer => PhoneWakeOutcome::NoSuchComputer,
    }
}
