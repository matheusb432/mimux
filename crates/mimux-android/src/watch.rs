//! The computers the phone follows, shared by the home screen and the wake relay: it runs the looks
//! and sends the wakes the tracker decides on, and moves its state on whenever someone reads it, so
//! the phone looks for its computers only while the home screen or the relay's page shows them.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use mimux_application::{
    ports::WakePacketSendError,
    wake_on_lan::send_wake_packet::{self, SendWakePacket},
};
use mimux_models::LocalNetwork;
use mimux_wake_on_lan::UdpWakePacketSender;

use crate::{
    computer_list::{ComputerList, ComputerListFile, ProbeAddresses},
    home::{ComputerName, HomeState},
    phone_network::{ReadPhoneNetworksError, read_phone_networks},
    probe::{PROBE_PORT, PROBE_TIMEOUT, Reach, probe},
    tracker::{ComputerTracker, WakeDecision},
};

/// A read this long after the one before counts as a return, which reads the list again and looks
/// for every computer at once, since what the watch knew has gone stale.
pub const WATCH_READ_GAP_MAX: Duration = Duration::from_secs(60);

/// What the watch reaches outside the process through: the phone's networks, the looks, and the
/// wake packets.
pub trait WatchPorts: Send + Sync + 'static {
    fn read_networks(&self) -> Result<Vec<LocalNetwork>, ReadPhoneNetworksError>;
    fn probe(&self, addresses: &ProbeAddresses) -> Reach;
    fn send_wake(&self, command: SendWakePacket) -> Result<(), WakePacketSendError>;
}

/// The phone's own networks, looks at the SSH port, and UDP wake packets.
#[derive(Clone, Copy, Debug, Default)]
pub struct PhonePorts;

impl WatchPorts for PhonePorts {
    fn read_networks(&self) -> Result<Vec<LocalNetwork>, ReadPhoneNetworksError> {
        read_phone_networks()
    }

    fn probe(&self, addresses: &ProbeAddresses) -> Reach {
        probe(addresses, PROBE_PORT, PROBE_TIMEOUT)
    }

    fn send_wake(&self, command: SendWakePacket) -> Result<(), WakePacketSendError> {
        send_wake_packet::execute(command, &UdpWakePacketSender)
    }
}

/// What a request to wake a computer led to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeOutcome {
    /// Its packets are on their way, and it shows as waking.
    Sending,
    /// The phone is not on the computer's home network, or cannot tell, so nothing went out.
    Refused,
    /// It is awake, waking, or just woke, so it shows no Wake.
    NotAsleep,
    /// The list has no computer by that name.
    NoSuchComputer,
}

/// The shared watch; clones watch the same computers.
#[derive(Clone)]
pub struct ComputerWatch {
    shared: Arc<Shared>,
}

struct Shared {
    ports: Box<dyn WatchPorts>,
    list_file: Option<ComputerListFile>,
    state: Mutex<WatchState>,
}

#[derive(Default)]
struct WatchState {
    tracker: ComputerTracker,
    read_at: Option<Instant>,
    networks_readable: Option<bool>,
    logged_summary: String,
}

impl ComputerWatch {
    /// Watches the computers of the list in `list_file`, or none without one.
    #[must_use]
    pub fn new(ports: impl WatchPorts, list_file: Option<ComputerListFile>) -> Self {
        Self {
            shared: Arc::new(Shared {
                ports: Box::new(ports),
                list_file,
                state: Mutex::default(),
            }),
        }
    }

    /// Reads the list again and makes a look for every computer due, as when the app comes to the
    /// front.
    pub fn look_again(&self) {
        let list = self.shared.load_list();
        let mut state = self.shared.lock();
        state.tracker.follow(&list);
        state.tracker.look_again();
        state.read_at = Some(Instant::now());
    }

    /// What the computers are doing at `now`. It takes in the looks that finished, moves each
    /// wake's progress on, and starts the looks that are due; after a gap of more than
    /// [`WATCH_READ_GAP_MAX`] since the last read it looks again first.
    #[must_use]
    pub fn read(&self, now: Instant) -> HomeState {
        let returning = self
            .shared
            .lock()
            .read_at
            .is_none_or(|read_at| now.saturating_duration_since(read_at) > WATCH_READ_GAP_MAX);
        if returning {
            self.look_again();
        }
        let networks = self.shared.ports.read_networks();
        let (due, state) = {
            let mut state = self.shared.lock();
            state.read_at = Some(now);
            state.take_networks(networks.as_deref());
            state.tracker.tick(now);
            let due = state.tracker.probes_due(now);
            let home = state.tracker.home_state();
            state.log_summary(&home);
            (due, home)
        };
        for request in due {
            let shared = Arc::clone(&self.shared);
            thread::spawn(move || {
                let reach = shared.ports.probe(&request.addresses);
                shared
                    .lock()
                    .tracker
                    .probed(&request.name, reach, Instant::now());
            });
        }
        state
    }

    /// Decides a press of Wake or Try again for `name` at `now`, from the networks the phone is on
    /// now, and sends the packets on a thread of their own when it goes ahead.
    #[must_use]
    pub fn request_wake(&self, name: &ComputerName, now: Instant) -> WakeOutcome {
        let networks = self.shared.ports.read_networks();
        let decision = {
            let mut state = self.shared.lock();
            state.take_networks(networks.as_deref());
            if !state.tracker.follows(name) {
                return WakeOutcome::NoSuchComputer;
            }
            state.tracker.request_wake(name, now)
        };
        match decision {
            WakeDecision::Send(command) => {
                log::info!(
                    "waking {}: sending to {} from {}",
                    name.as_str(),
                    command.route.destination,
                    command.route.local_address
                );
                let shared = Arc::clone(&self.shared);
                let name = name.clone();
                thread::spawn(move || shared.send_wake(&name, command));
                WakeOutcome::Sending
            }
            WakeDecision::Refused => {
                log::info!(
                    "not waking {}: the phone is not on its home network",
                    name.as_str()
                );
                WakeOutcome::Refused
            }
            WakeDecision::Ignored => WakeOutcome::NotAsleep,
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, WatchState> {
        // The state stays whole across a panicking look: each change to it is one call.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn load_list(&self) -> ComputerList {
        let Some(list_file) = &self.list_file else {
            return ComputerList::default();
        };
        match list_file.load() {
            Ok(Some(list)) => {
                log::info!(
                    "{} computers in {}",
                    list.computers().len(),
                    list_file.path().display()
                );
                list
            }
            Ok(None) => {
                log::info!("no computer list at {}", list_file.path().display());
                ComputerList::default()
            }
            Err(error) => {
                log::warn!(
                    "{} holds no usable computer list: {error}",
                    list_file.path().display()
                );
                ComputerList::default()
            }
        }
    }

    /// Sends a wake's packets, taking the wake back when they did not go out.
    fn send_wake(&self, name: &ComputerName, command: SendWakePacket) {
        if let Err(error) = self.ports.send_wake(command) {
            log::warn!(
                "the wake for {} did not go out: {}",
                name.as_str(),
                error_chain(&error)
            );
            self.lock().tracker.wake_not_sent(name);
        }
    }
}

impl WatchState {
    fn take_networks(&mut self, networks: Result<&[LocalNetwork], &ReadPhoneNetworksError>) {
        let readable = networks.is_ok();
        if self.networks_readable.replace(readable) != Some(readable) {
            match networks {
                Ok(networks) => log::info!("the phone's networks: {networks:?}"),
                Err(error) => log::warn!("the app cannot tell which network it is on: {error}"),
            }
        }
        self.tracker.read_networks(networks.ok());
    }

    fn log_summary(&mut self, home: &HomeState) {
        let summary = home.summary();
        if self.logged_summary != summary {
            log::info!("computers: {summary}");
            self.logged_summary = summary;
        }
    }
}

/// An error and its causes, outermost first, on one line.
fn error_chain(error: &dyn std::error::Error) -> String {
    std::iter::successors(Some(error), |error| error.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}
