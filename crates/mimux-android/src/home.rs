//! The home screen's state: the computers on this phone, what each is doing, and whether the phone
//! is on their network.

use std::{fmt, rc::Rc, time::Duration};

use slint::{ModelRc, SharedString, VecModel};

use crate::{
    relay::RelayStatus,
    screens::{
        AppWindow, ComputerKind, ComputerStatus, ComputerView, HomeView, NetworkStatus, RelayState,
        RelayView,
    },
};

/// How long a computer usually takes to answer after a wake, which the waking progress fills
/// towards.
pub const WAKE_DURATION_TYPICAL: Duration = Duration::from_secs(30);

/// What the home screen shows. With no computers it says how to add them, whatever the network.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeState {
    pub network: PhoneNetwork,
    pub computers: Vec<Computer>,
}

/// Whether the phone is on the computers' network, the only one a wake reaches them from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PhoneNetwork {
    #[default]
    Home,
    Elsewhere,
    /// The phone does not let the app read what it needs to tell.
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Computer {
    pub name: ComputerName,
    pub kind: ComputerKind,
    pub state: ComputerState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComputerState {
    Awake,
    /// Not looked for yet, or the phone could not try any of its addresses.
    Unknown,
    /// Asleep or off; `since` is when it was last seen awake, when the app knows.
    Asleep {
        since: Option<TimeOfDay>,
    },
    /// A wake went out `elapsed` ago and the computer has not answered yet.
    Waking {
        elapsed: Duration,
    },
    /// It answered `after` its wake went out.
    Woke {
        after: Duration,
    },
    /// It did not answer within `waited` of its wake.
    WakeFailed {
        waited: Duration,
    },
}

/// A computer's name as the screen shows it: never blank.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComputerName(String);

impl ComputerName {
    /// The name without surrounding whitespace, or `None` when nothing else is left.
    #[must_use]
    pub fn new(name: &str) -> Option<Self> {
        let name = name.trim();
        (!name.is_empty()).then(|| Self(name.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An hour and minute on the phone's clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimeOfDay {
    hour: u8,
    minute: u8,
}

impl TimeOfDay {
    /// The time, or `None` past 23:59.
    #[must_use]
    pub fn new(hour: u8, minute: u8) -> Option<Self> {
        (hour < 24 && minute < 60).then_some(Self { hour, minute })
    }
}

/// The 24-hour clock both of the app's languages use: "18:05".
impl fmt::Display for TimeOfDay {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:02}:{:02}", self.hour, self.minute)
    }
}

impl HomeState {
    /// Each computer's name and state on one line, for the app's log.
    #[must_use]
    pub fn summary(&self) -> String {
        let computers = self
            .computers
            .iter()
            .map(|computer| {
                let state = match computer.state {
                    ComputerState::Awake => "awake".to_owned(),
                    ComputerState::Unknown => "unknown".to_owned(),
                    ComputerState::Asleep { .. } => "asleep or off".to_owned(),
                    ComputerState::Waking { .. } => "waking".to_owned(),
                    ComputerState::Woke { after } => format!("woke after {} s", after.as_secs()),
                    ComputerState::WakeFailed { waited } => {
                        format!("no answer after {} s", waited.as_secs())
                    }
                };
                format!("{} {state}", computer.name.as_str())
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("{:?}: {computers}", self.network)
    }

    /// Shows this state on the window's home screen.
    pub fn show(&self, window: &AppWindow) {
        window.set_home(self.view());
    }

    fn view(&self) -> HomeView {
        let can_wake = self.network == PhoneNetwork::Home;
        let computers = self
            .computers
            .iter()
            .map(|computer| computer.view(can_wake))
            .collect::<Vec<_>>();
        HomeView {
            computers: ModelRc::from(Rc::new(VecModel::from(computers))),
            network: match self.network {
                PhoneNetwork::Home => NetworkStatus::Home,
                PhoneNetwork::Elsewhere => NetworkStatus::Elsewhere,
                PhoneNetwork::Unknown => NetworkStatus::Unknown,
            },
        }
    }
}

impl Computer {
    fn view(&self, can_wake: bool) -> ComputerView {
        let mut view = ComputerView {
            name: SharedString::from(self.name.as_str()),
            kind: self.kind,
            can_wake,
            waking_typical_seconds: whole_seconds(WAKE_DURATION_TYPICAL),
            ..ComputerView::default()
        };
        match self.state {
            ComputerState::Awake => view.status = ComputerStatus::Awake,
            ComputerState::Unknown => view.status = ComputerStatus::Unknown,
            ComputerState::Asleep { since } => {
                view.status = ComputerStatus::Asleep;
                view.asleep_since = since.map_or_default(|time| time.to_string()).into();
            }
            ComputerState::Waking { elapsed } => {
                view.status = ComputerStatus::Waking;
                view.waking_elapsed_seconds = whole_seconds(elapsed);
                view.waking_progress =
                    (elapsed.as_secs_f32() / WAKE_DURATION_TYPICAL.as_secs_f32()).min(1.0);
            }
            ComputerState::Woke { after } => {
                view.status = ComputerStatus::Woke;
                view.woke_after_seconds = whole_seconds(after);
            }
            ComputerState::WakeFailed { waited } => {
                view.status = ComputerStatus::WakeFailed;
                view.unanswered_minutes = whole_seconds(waited) / 60;
            }
        }
        view
    }
}

impl RelayStatus {
    /// Shows this status in the home screen's relay line.
    pub fn show(self, window: &AppWindow) {
        window.set_relay(self.view());
    }

    fn view(self) -> RelayView {
        let (state, address) = match self {
            Self::Starting => (RelayState::Starting, String::new()),
            Self::Listening { .. } => {
                (RelayState::Running, self.page_address().unwrap_or_default())
            }
            Self::NoTailnetAddress => (RelayState::NoTailnet, String::new()),
            Self::CannotListen { address } => (RelayState::CannotListen, address.to_string()),
            Self::Stopped => (RelayState::Stopped, String::new()),
        };
        RelayView {
            state,
            address: address.into(),
        }
    }
}

fn whole_seconds(duration: Duration) -> i32 {
    i32::try_from(duration.as_secs()).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use slint::Model as _;

    use super::{
        Computer, ComputerKind, ComputerName, ComputerState, ComputerStatus, HomeState,
        NetworkStatus, PhoneNetwork, TimeOfDay,
    };

    fn tower(state: ComputerState) -> Computer {
        Computer {
            name: ComputerName::new("tower").unwrap(),
            kind: ComputerKind::Desktop,
            state,
        }
    }

    #[test]
    fn a_computer_name_is_trimmed_and_never_blank() {
        assert_eq!(ComputerName::new("  gus ").unwrap().as_str(), "gus");
        assert_eq!(ComputerName::new(" \t"), None);
    }

    #[test]
    fn a_time_of_day_stops_at_23_59_and_shows_on_a_24_hour_clock() {
        assert_eq!(TimeOfDay::new(18, 5).unwrap().to_string(), "18:05");
        assert_eq!(TimeOfDay::new(0, 0).unwrap().to_string(), "00:00");
        assert_eq!(TimeOfDay::new(24, 0), None);
        assert_eq!(TimeOfDay::new(23, 60), None);
    }

    #[test]
    fn only_a_phone_on_the_home_network_can_wake() {
        let asleep = ComputerState::Asleep { since: None };
        for (network, status, can_wake) in [
            (PhoneNetwork::Home, NetworkStatus::Home, true),
            (PhoneNetwork::Elsewhere, NetworkStatus::Elsewhere, false),
            (PhoneNetwork::Unknown, NetworkStatus::Unknown, false),
        ] {
            let view = HomeState {
                network,
                computers: vec![tower(asleep)],
            }
            .view();
            assert_eq!(view.network, status);
            assert_eq!(
                view.computers.iter().next().unwrap().can_wake,
                can_wake,
                "{network:?}"
            );
        }
    }

    #[test]
    fn each_state_carries_the_values_its_card_shows() {
        let view = |state| tower(state).view(true);

        let asleep = view(ComputerState::Asleep {
            since: TimeOfDay::new(18, 5),
        });
        assert_eq!(
            (asleep.status, asleep.asleep_since.as_str()),
            (ComputerStatus::Asleep, "18:05")
        );
        let asleep = view(ComputerState::Asleep { since: None });
        assert_eq!(asleep.asleep_since, "");

        let waking = view(ComputerState::Waking {
            elapsed: Duration::from_secs(12),
        });
        assert_eq!(waking.status, ComputerStatus::Waking);
        assert_eq!(waking.waking_elapsed_seconds, 12);
        assert_eq!(waking.waking_typical_seconds, 30);
        assert!((waking.waking_progress - 0.4).abs() < 1e-6);

        let late = view(ComputerState::Waking {
            elapsed: Duration::from_secs(95),
        });
        assert!(
            (late.waking_progress - 1.0).abs() < f32::EPSILON,
            "the bar stops full"
        );

        let woke = view(ComputerState::Woke {
            after: Duration::from_secs(24),
        });
        assert_eq!(
            (woke.status, woke.woke_after_seconds),
            (ComputerStatus::Woke, 24)
        );

        let failed = view(ComputerState::WakeFailed {
            waited: Duration::from_secs(180),
        });
        assert_eq!(
            (failed.status, failed.unanswered_minutes),
            (ComputerStatus::WakeFailed, 3)
        );
    }
}
