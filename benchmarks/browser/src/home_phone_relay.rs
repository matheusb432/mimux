//! A home phone's wake relay, as mimux-android runs it, on the loopback address in front of
//! stand-in surroundings: the Wi-Fi network the phone is on, what a look at each of its computers
//! finds, and the wake packets it sends, which go nowhere. Its WebTransport listener admits one
//! page, the check's server, and keeps its certificates in a directory of its own.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddrV4},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use jiff::Timestamp;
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
    connections::{
        ConnectionAuthenticationAccess, ConnectionOrigin, wake_relay::WakeRelayCertificate,
    },
    phone_computer_list::ProbeAddresses,
    wake_on_lan::{MacAddress, MagicPacket, WakePacketRoute},
};
use tempfile::TempDir;

use crate::app::ServerProcess;

/// The phone's desktop, asleep until a check says otherwise.
pub const TOWER: PhoneComputer = PhoneComputer {
    name: "tower",
    mac: "02:00:00:00:00:0a",
    address: "tower.test",
};
/// The phone's laptop, awake until a check says otherwise.
pub const GUS: PhoneComputer = PhoneComputer {
    name: "gus",
    mac: "02:00:00:00:00:0b",
    address: "gus.test",
};
const HOME_GATEWAY: &str = "02:00:00:00:00:01";
const CAFE_GATEWAY: &str = "02:00:00:00:00:02";
const COMPUTERS: &str = r#"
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
const LISTEN_ADDRESS_CHECK_INTERVAL: Duration = Duration::from_millis(100);
const LISTEN_WAIT_MAX: Duration = Duration::from_secs(10);
/// How long a server may take to read the relay's certificates after it starts.
const CERTIFICATES_READ_MAX: Duration = Duration::from_secs(20);

/// One of the computers the phone's list names.
#[derive(Clone, Copy, Debug)]
pub struct PhoneComputer {
    pub name: &'static str,
    mac: &'static str,
    address: &'static str,
}

/// Where the phone is, what a look at each address finds, and the packets that went out.
#[derive(Default)]
struct Surroundings {
    network: Mutex<Option<LocalNetwork>>,
    reach: Mutex<HashMap<&'static str, Reach>>,
    sent: Mutex<Vec<MagicPacket>>,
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
        _route: &WakePacketRoute,
    ) -> Result<(), WakePacketSendError> {
        lock(&self.0.sent).push(packet.clone());
        Ok(())
    }
}

/// A wake relay on `127.0.0.1` whose phone is on the home Wi-Fi, with [`TOWER`] asleep and
/// [`GUS`] awake.
pub struct HomePhoneRelay {
    surroundings: Arc<Surroundings>,
    listen: SocketAddrV4,
    /// Held so the relay runs until this is dropped.
    _relay: Relay,
    _list_directory: TempDir,
    _certificate_directory: TempDir,
}

impl HomePhoneRelay {
    /// Starts the relay at a free port, admitting the WebTransport sessions of `page` alone, and
    /// waits until it listens.
    ///
    /// # Errors
    ///
    /// Returns an error when its directories cannot be written or it does not listen in time.
    pub fn start(page: ConnectionOrigin) -> Result<Self> {
        let list_directory = tempfile::tempdir().context("creating the phone's list directory")?;
        let certificate_directory =
            tempfile::tempdir().context("creating the relay's certificate directory")?;
        std::fs::write(
            list_directory.path().join(ComputerListFile::FILE_NAME),
            COMPUTERS,
        )
        .context("writing the phone's computer list")?;
        let surroundings = Arc::new(Surroundings {
            network: Mutex::new(Some(network_behind(HOME_GATEWAY)?)),
            reach: Mutex::new(HashMap::from([
                (TOWER.address, Reach::Silent),
                (GUS.address, Reach::Answered),
            ])),
            sent: Mutex::default(),
        });
        let watch = ComputerWatch::new(
            StandIns(Arc::clone(&surroundings)),
            Some(ComputerListFile::in_directory(list_directory.path())),
        );
        let relay = Relay::start(
            watch,
            RelaySettings {
                port: 0,
                address_check_interval: LISTEN_ADDRESS_CHECK_INTERVAL,
                listen_address: Box::new(|| Some(Ipv4Addr::LOCALHOST)),
                certificate_directory: Some(certificate_directory.path().to_owned()),
                page_origins: PageOriginRule::Only(vec![page]),
                wall_clock: WallClock::system(),
            },
        )
        .context("starting the wake relay")?;
        let listen = listening(&relay)?;
        Ok(Self {
            surroundings,
            listen,
            _relay: relay,
            _list_directory: list_directory,
            _certificate_directory: certificate_directory,
        })
    }

    /// The relay's page, which a server's `[remote] wake_relay` names: `http://127.0.0.1:<port>/`.
    #[must_use]
    pub fn page(&self) -> String {
        format!("http://{}/", self.listen)
    }

    /// Makes a look at `computer` find it awake, or silent as a sleeping machine is.
    pub fn set_awake(&self, computer: PhoneComputer, awake: bool) {
        let reach = if awake {
            Reach::Answered
        } else {
            Reach::Silent
        };
        lock(&self.surroundings.reach).insert(computer.address, reach);
    }

    /// Puts the phone on its home Wi-Fi, or on another network.
    ///
    /// # Errors
    ///
    /// Returns an error when the stand-in network cannot be built.
    pub fn set_at_home(&self, at_home: bool) -> Result<()> {
        let gateway = if at_home { HOME_GATEWAY } else { CAFE_GATEWAY };
        *lock(&self.surroundings.network) = Some(network_behind(gateway)?);
        Ok(())
    }

    /// How many wake packets for `computer` the phone sent.
    ///
    /// # Errors
    ///
    /// Returns an error when the computer's card address is malformed.
    pub fn wake_packets_for(&self, computer: PhoneComputer) -> Result<usize> {
        let mac: MacAddress = computer
            .mac
            .parse()
            .context("parsing the computer's card")?;
        let packet = MagicPacket::from_mac(mac);
        Ok(lock(&self.surroundings.sent)
            .iter()
            .filter(|sent| **sent == packet)
            .count())
    }
}

/// Waits until `server`, whose configuration names a relay, hands on the relay's certificates in
/// its answers, and returns when the last of them expires.
///
/// # Errors
///
/// Returns an error when the server does not answer or hands on none in time.
pub async fn relay_certificates_end(server: &ServerProcess) -> Result<Timestamp> {
    let client = server.client().await?;
    let deadline = Instant::now() + CERTIFICATES_READ_MAX;
    loop {
        let authentication = client.connection_authentication().await?;
        if let ConnectionAuthenticationAccess::Authenticated {
            wake_relay: Some(relay),
            ..
        } = &authentication.access
            && let Some(end) = relay
                .certificates
                .including_expired()
                .iter()
                .map(WakeRelayCertificate::not_after)
                .max()
        {
            return Ok(end);
        }
        ensure!(
            Instant::now() < deadline,
            "the server handed on none of the relay's certificates within {CERTIFICATES_READ_MAX:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn network_behind(gateway: &str) -> Result<LocalNetwork> {
    Ok(LocalNetwork {
        interface: NetworkInterfaceName::try_new("wlan0".to_owned())?,
        address: Ipv4Addr::new(192, 168, 1, 20),
        broadcast_address: Ipv4Addr::new(192, 168, 1, 255),
        gateway_mac: Some(gateway.parse()?),
    })
}

fn listening(relay: &Relay) -> Result<SocketAddrV4> {
    let deadline = Instant::now() + LISTEN_WAIT_MAX;
    loop {
        match relay.status() {
            RelayStatus::Listening { address } => return Ok(address),
            RelayStatus::Starting => {}
            status => bail!("the wake relay does not listen: {status:?}"),
        }
        if Instant::now() >= deadline {
            bail!("the wake relay did not listen within {LISTEN_WAIT_MAX:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
