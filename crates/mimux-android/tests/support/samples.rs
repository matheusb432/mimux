//! The home screen's states with invented sample computers, tower and gus.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    time::Duration,
};

use anyhow::Context as _;
use mimux_android::{
    Computer, ComputerKind, ComputerState, HomeState, PhoneNetwork, RELAY_PORT, RelayStatus,
    TimeOfDay, UpdateOffer, UpdateStatus,
};
use mimux_models::{
    android_app::{AndroidVersionCode, AndroidVersionName},
    phone_computer_list::PhoneComputerName,
};

/// A sample tailnet address for the phone, and the relay's port.
const RELAY_ADDRESS: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(100, 64, 0, 12), RELAY_PORT);

/// The relay serving its page, as the home screen's samples show it.
pub const RELAY_RUNNING: RelayStatus = RelayStatus::Listening {
    address: RELAY_ADDRESS,
};

/// The relay's other states, each with the name its picture takes.
pub const RELAY_NOT_RUNNING: [(RelayStatus, &str); 4] = [
    (RelayStatus::Starting, "relay-starting"),
    (RelayStatus::NoTailnetAddress, "relay-no-tailnet"),
    (
        RelayStatus::CannotListen {
            address: RELAY_ADDRESS,
        },
        "relay-cannot-listen",
    ),
    (RelayStatus::Stopped, "relay-stopped"),
];

type UpdateSample = (fn(UpdateOffer) -> UpdateStatus, &'static str);

/// Each state of an offered update but the first, available, with the name its picture takes.
pub const UPDATE_STATES_AFTER_OFFER: [UpdateSample; 4] = [
    (UpdateStatus::Downloading, "update-downloading"),
    (UpdateStatus::Confirming, "update-confirming"),
    (UpdateStatus::NeedsPermission, "update-needs-permission"),
    (UpdateStatus::Failed, "update-failed"),
];

/// A sample build that tower's server offers, in `state`.
pub fn offered_update(state: fn(UpdateOffer) -> UpdateStatus) -> anyhow::Result<UpdateStatus> {
    Ok(state(UpdateOffer {
        version_name: AndroidVersionName::new("0.1.0+0123456789ab".to_owned())?,
        version_code: AndroidVersionCode::new(29_431_000)?,
        apk_url: "https://tower.example.ts.net/android-app/releases/29431000/armeabi-v7a"
            .to_owned(),
    }))
}

/// How many computers, `lab-1` and on, the list that outgrows the screen adds to tower and gus;
/// the last is asleep.
pub const MANY_COMPUTERS_MORE: usize = 6;

/// One of the home screen's states, as the render check draws it.
#[derive(Clone, Copy, Debug)]
pub enum Sample {
    AllAwake,
    OneAsleep,
    Waking,
    Woke,
    WakeFailed,
    OffHomeNetwork,
    NoComputers,
    ComputerUnknown,
    NetworkUnknown,
    ManyComputers,
}

impl Sample {
    pub const ALL: [Self; 10] = [
        Self::AllAwake,
        Self::OneAsleep,
        Self::Waking,
        Self::Woke,
        Self::WakeFailed,
        Self::OffHomeNetwork,
        Self::NoComputers,
        Self::ComputerUnknown,
        Self::NetworkUnknown,
        Self::ManyComputers,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::AllAwake => "1-all-awake",
            Self::OneAsleep => "2-one-asleep",
            Self::Waking => "3-waking",
            Self::Woke => "4-woke",
            Self::WakeFailed => "5-wake-failed",
            Self::OffHomeNetwork => "6-off-home-network",
            Self::NoComputers => "7-no-computers",
            Self::ComputerUnknown => "8-computer-unknown",
            Self::NetworkUnknown => "9-network-unknown",
            Self::ManyComputers => "10-many-computers",
        }
    }

    pub fn state(self) -> anyhow::Result<HomeState> {
        let asleep = ComputerState::Asleep {
            since: TimeOfDay::new(18, 5),
        };
        let tower = match self {
            Self::AllAwake | Self::NoComputers => ComputerState::Awake,
            Self::OneAsleep | Self::OffHomeNetwork | Self::NetworkUnknown | Self::ManyComputers => {
                asleep
            }
            Self::ComputerUnknown => ComputerState::Unknown,
            Self::Waking => ComputerState::Waking {
                elapsed: Duration::from_secs(12),
            },
            Self::Woke => ComputerState::Woke {
                after: Duration::from_secs(24),
            },
            Self::WakeFailed => ComputerState::WakeFailed {
                waited: Duration::from_secs(180),
            },
        };
        let mut computers = match self {
            Self::NoComputers => Vec::new(),
            _ => vec![
                computer("tower", ComputerKind::Desktop, tower)?,
                computer("gus", ComputerKind::Laptop, ComputerState::Awake)?,
            ],
        };
        if let Self::ManyComputers = self {
            computers.extend(lab_computers(asleep)?);
        }
        let network = match self {
            Self::OffHomeNetwork => PhoneNetwork::Elsewhere,
            Self::NetworkUnknown => PhoneNetwork::Unknown,
            _ => PhoneNetwork::Home,
        };
        Ok(HomeState { network, computers })
    }
}

/// The computers `lab-1` and on that the list outgrowing the screen adds, the last in `last_state`
/// and the others awake.
fn lab_computers(last_state: ComputerState) -> anyhow::Result<Vec<Computer>> {
    (1..=MANY_COMPUTERS_MORE)
        .map(|index| {
            let state = if index == MANY_COMPUTERS_MORE {
                last_state
            } else {
                ComputerState::Awake
            };
            computer(&format!("lab-{index}"), ComputerKind::Desktop, state)
        })
        .collect()
}

fn computer(name: &str, kind: ComputerKind, state: ComputerState) -> anyhow::Result<Computer> {
    Ok(Computer {
        name: PhoneComputerName::new(name).context("a sample computer's name is blank")?,
        kind,
        state,
    })
}
