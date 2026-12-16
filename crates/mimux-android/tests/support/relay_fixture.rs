//! A wake relay on the loopback address in front of a watch whose phone networks, looks, and wake
//! packets are stand-ins the test sets.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddrV4},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::Context as _;
use mimux_android::{
    ComputerListFile, ComputerWatch, PageOriginRule, Reach, ReadPhoneNetworksError, Relay,
    RelaySettings, RelayStatus, WallClock, WatchPorts,
};
use mimux_application::{
    ports::{WakePacketSendError, WakePacketSender},
    wake_on_lan::send_wake_packet::{self, SendWakePacket},
};
use mimux_models::{
    LocalNetwork, NetworkInterfaceName,
    phone_computer_list::ProbeAddresses,
    wake_on_lan::{MagicPacket, WakePacketRoute},
};
use tempfile::TempDir;

pub const HOME_GATEWAY: &str = "02:00:00:00:00:01";
pub const CAFE_GATEWAY: &str = "02:00:00:00:00:02";
const COMPUTERS: &str = r#"
page_origins = ["https://desk.tail1234.ts.net"]
[[computers]]
name = "tower"
mac = "02:00:00:00:00:0a"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["tower.test"]

[[computers]]
name = "gus"
kind = "laptop"
mac = "02:00:00:00:00:0b"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["gus.test"]
"#;
pub const ADDRESS_CHECK_INTERVAL: Duration = Duration::from_millis(100);
const SETTLE_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// The phone's surroundings as the test sets them: the Wi-Fi network it is on, what a look at each
/// address finds, and the packets that went out.
#[derive(Default)]
struct Surroundings {
    network: Mutex<Option<LocalNetwork>>,
    reach: Mutex<HashMap<String, Reach>>,
    sent: Mutex<Vec<(MagicPacket, WakePacketRoute)>>,
}

#[derive(Clone)]
struct StandIns(Arc<Surroundings>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WatchPorts for StandIns {
    fn read_networks(&self) -> Result<Vec<LocalNetwork>, ReadPhoneNetworksError> {
        Ok(lock(&self.0.network).clone().into_iter().collect())
    }

    fn probe(&self, addresses: &ProbeAddresses, _timeout: Duration) -> Reach {
        let reach = lock(&self.0.reach);
        addresses
            .as_slice()
            .iter()
            .find_map(|address| reach.get(address.as_str()).copied())
            .unwrap_or(Reach::Inconclusive)
    }

    fn send_wake(&self, command: SendWakePacket) -> Result<(), WakePacketSendError> {
        send_wake_packet::execute(command, self)
    }
}

impl WakePacketSender for StandIns {
    fn send(
        &self,
        packet: &MagicPacket,
        route: &WakePacketRoute,
    ) -> Result<(), WakePacketSendError> {
        lock(&self.0.sent).push((packet.clone(), route.clone()));
        Ok(())
    }
}

/// A relay on the loopback address in front of tower, asleep, and gus, awake, with the phone on
/// their home network, keeping its certificates in a directory of its own, on a wall clock the test
/// sets behind the real one.
pub struct RelayFixture {
    surroundings: Arc<Surroundings>,
    listen_address: Arc<Mutex<Option<Ipv4Addr>>>,
    watch: ComputerWatch,
    page_origins: PageOriginRule,
    /// How many seconds the relay's wall clock is behind the real one.
    clock_behind_seconds: Arc<AtomicU64>,
    pub relay: Relay,
    list_directory: TempDir,
    certificate_directory: TempDir,
}

impl RelayFixture {
    pub fn start() -> anyhow::Result<Self> {
        Self::start_with(Some(Ipv4Addr::LOCALHOST), PageOriginRule::ComputerList)
    }

    /// The relay listening at `address`, or at nothing while it is `None`.
    pub fn start_with_address(address: Option<Ipv4Addr>) -> anyhow::Result<Self> {
        Self::start_with(address, PageOriginRule::ComputerList)
    }

    /// The relay listening at `address` and admitting the sessions of the pages `page_origins`
    /// names.
    pub fn start_with(
        address: Option<Ipv4Addr>,
        page_origins: PageOriginRule,
    ) -> anyhow::Result<Self> {
        Self::start_on_clock(address, page_origins, Duration::ZERO)
    }

    /// The relay on a wall clock `behind` the real one.
    pub fn start_behind(behind: Duration) -> anyhow::Result<Self> {
        Self::start_on_clock(
            Some(Ipv4Addr::LOCALHOST),
            PageOriginRule::ComputerList,
            behind,
        )
    }

    fn start_on_clock(
        address: Option<Ipv4Addr>,
        page_origins: PageOriginRule,
        behind: Duration,
    ) -> anyhow::Result<Self> {
        let list_directory = tempfile::tempdir()?;
        let certificate_directory = tempfile::tempdir()?;
        std::fs::write(
            list_directory.path().join(ComputerListFile::FILE_NAME),
            COMPUTERS,
        )?;
        let surroundings = Arc::new(Surroundings {
            network: Mutex::default(),
            reach: Mutex::new(HashMap::from([
                ("tower.test".to_owned(), Reach::Silent),
                ("gus.test".to_owned(), Reach::Answered),
            ])),
            sent: Mutex::default(),
        });
        let watch = ComputerWatch::new(
            StandIns(Arc::clone(&surroundings)),
            Some(ComputerListFile::in_directory(list_directory.path())),
        );
        let listen_address = Arc::new(Mutex::new(address));
        let clock_behind_seconds = Arc::new(AtomicU64::new(behind.as_secs()));
        let relay = start_relay(
            watch.clone(),
            &listen_address,
            certificate_directory.path(),
            page_origins.clone(),
            &clock_behind_seconds,
        )?;
        let fixture = Self {
            surroundings,
            listen_address,
            watch,
            page_origins,
            clock_behind_seconds,
            relay,
            list_directory,
            certificate_directory,
        };
        fixture.set_gateway(HOME_GATEWAY)?;
        Ok(fixture)
    }

    /// Stops the relay and starts another over the same watch and certificate directory, as the
    /// phone does when the app's process starts again.
    pub fn restart(&mut self) -> anyhow::Result<()> {
        self.relay = start_relay(
            self.watch.clone(),
            &self.listen_address,
            self.certificate_directory.path(),
            self.page_origins.clone(),
            &self.clock_behind_seconds,
        )?;
        Ok(())
    }

    /// Sets the relay's wall clock `behind` the real one, in whole seconds.
    pub fn set_clock_behind(&self, behind: Duration) {
        self.clock_behind_seconds
            .store(behind.as_secs(), Ordering::Relaxed);
    }

    /// The address the relay listens at, once it does.
    pub fn listening(&self) -> anyhow::Result<SocketAddrV4> {
        settle(|| match self.relay.status() {
            RelayStatus::Listening { address } => Some(address),
            _ => None,
        })
        .with_context(|| format!("the relay is not listening: {:?}", self.relay.status()))
    }

    /// Waits for the relay to report `status`.
    pub fn settle_on(&self, status: RelayStatus) -> anyhow::Result<()> {
        settle(|| (self.relay.status() == status).then_some(()))
            .with_context(|| format!("the relay is {:?}, not {status:?}", self.relay.status()))
    }

    /// Gives the phone the address `address` to listen at, or none.
    pub fn set_listen_address(&self, address: Option<Ipv4Addr>) {
        *lock(&self.listen_address) = address;
    }

    /// Puts the phone on the Wi-Fi network whose router has the card `gateway`.
    pub fn set_gateway(&self, gateway: &str) -> anyhow::Result<()> {
        *lock(&self.surroundings.network) = Some(LocalNetwork {
            interface: NetworkInterfaceName::try_new("wlan0".to_owned())?,
            address: Ipv4Addr::new(192, 168, 1, 20),
            broadcast_address: Ipv4Addr::new(192, 168, 1, 255),
            gateway_mac: Some(gateway.parse()?),
        });
        Ok(())
    }

    /// Makes a look at `address` find `reach`.
    pub fn set_reach(&self, address: &str, reach: Reach) {
        lock(&self.surroundings.reach).insert(address.to_owned(), reach);
    }

    /// Writes `text` over the phone's computer list, as adb does.
    pub fn write_computer_list(&self, text: &str) -> anyhow::Result<()> {
        std::fs::write(
            self.list_directory.path().join(ComputerListFile::FILE_NAME),
            text,
        )?;
        Ok(())
    }

    pub fn sent(&self) -> Vec<(MagicPacket, WakePacketRoute)> {
        lock(&self.surroundings.sent).clone()
    }
}

fn start_relay(
    watch: ComputerWatch,
    listen_address: &Arc<Mutex<Option<Ipv4Addr>>>,
    certificate_directory: &Path,
    page_origins: PageOriginRule,
    clock_behind_seconds: &Arc<AtomicU64>,
) -> anyhow::Result<Relay> {
    let clock_behind_seconds = Arc::clone(clock_behind_seconds);
    Ok(Relay::start(
        watch,
        RelaySettings {
            port: 0,
            address_check_interval: ADDRESS_CHECK_INTERVAL,
            listen_address: Box::new({
                let listen_address = Arc::clone(listen_address);
                move || *lock(&listen_address)
            }),
            certificate_directory: Some(certificate_directory.to_owned()),
            page_origins,
            wall_clock: WallClock::new(move || {
                let behind = Duration::from_secs(clock_behind_seconds.load(Ordering::Relaxed));
                SystemTime::now()
                    .checked_sub(behind)
                    .unwrap_or(SystemTime::UNIX_EPOCH)
            }),
        },
    )?)
}

/// Waits up to [`SETTLE_TIMEOUT`] for `attempt` to return a value.
pub fn settle<T>(mut attempt: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + SETTLE_TIMEOUT;
    loop {
        if let Some(value) = attempt() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(POLL_INTERVAL);
    }
}
