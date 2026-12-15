use std::{fmt, net::IpAddr, num::NonZeroU16, str::FromStr, time::Duration};

use thiserror::Error;

pub mod build_identity;
pub mod client_event;
pub mod client_start;
pub mod device_lock;
pub mod wake_relay;

/// Names the port of the server instance a client reaches when no flag selects one.
pub const SERVER_PORT_VARIABLE: &str = "MIMUX_PORT";

/// A fixed listener port in persisted configuration or an installed command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfiguredServerPort(NonZeroU16);

#[derive(Debug, Error)]
#[error("port must be an integer from 1 through 65535")]
pub struct ConfiguredServerPortError;

impl ConfiguredServerPort {
    /// Port the server and local clients use when nothing selects another.
    pub const DEFAULT: Self = Self(NonZeroU16::new(7681).unwrap());

    pub fn try_new(value: u16) -> Result<Self, ConfiguredServerPortError> {
        NonZeroU16::new(value)
            .map(Self)
            .ok_or(ConfiguredServerPortError)
    }

    #[must_use]
    pub const fn get(self) -> u16 {
        self.0.get()
    }
}

impl fmt::Display for ConfiguredServerPort {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for ConfiguredServerPort {
    type Err = ConfiguredServerPortError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_new(value.parse().map_err(|_| ConfiguredServerPortError)?)
    }
}

#[derive(Clone)]
pub struct ConnectionCredential(String);

#[derive(Debug, Error)]
#[error("the connection credential is invalid")]
pub struct ConnectionCredentialError;

impl ConnectionCredential {
    pub fn parse(value: String) -> Result<Self, ConnectionCredentialError> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(ConnectionCredentialError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        Self(
            bytes
                .into_iter()
                .flat_map(|byte| {
                    [
                        char::from(HEX[usize::from(byte >> 4)]),
                        char::from(HEX[usize::from(byte & 15)]),
                    ]
                })
                .collect(),
        )
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ConnectionCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ConnectionCredential([redacted])")
    }
}

/// On-disk format of the private host credential that authorizes local process roots.
///
/// The server writes the file beside its database; the installed CLI and the server's
/// connection command read it. Each adapter owns only the file I/O.
pub struct HostCredentialFile;

#[derive(Debug, Error)]
pub enum HostCredentialError {
    #[error("the host credential must be readable only by its owner; set its permissions to 600")]
    SharedPermissions,
    #[error("the host credential is invalid")]
    Invalid(#[from] ConnectionCredentialError),
}

impl HostCredentialFile {
    /// File name inside the Mimux data directory.
    pub const NAME: &'static str = "host-credential";
    /// Bytes to read: one 64-character credential plus one byte that exposes trailing data.
    pub const READ_BYTES_MAX: u64 = 65;

    /// Decodes file `contents` read through [`Self::READ_BYTES_MAX`].
    ///
    /// `unix_mode` carries the file's Unix permission bits where the platform has them.
    ///
    /// # Errors
    ///
    /// Returns an error when group or other users can access the file or its contents are not
    /// one encoded credential.
    pub fn decode(
        unix_mode: Option<u32>,
        contents: String,
    ) -> Result<ConnectionCredential, HostCredentialError> {
        if unix_mode.is_some_and(|mode| mode & 0o077 != 0) {
            return Err(HostCredentialError::SharedPermissions);
        }
        Ok(ConnectionCredential::parse(contents)?)
    }
}

#[derive(Clone)]
pub struct PairingCredential(String);

impl PairingCredential {
    pub fn parse(value: String) -> Result<Self, ConnectionCredentialError> {
        if value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(Self(value));
        }
        ConnectionCredential::parse(value).map(|credential| Self(credential.0))
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PairingCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PairingCredential([redacted])")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PairedDeviceId(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionLabel(String);

/// A paired device, as a credential it sent identified it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthenticatedDevice {
    pub id: PairedDeviceId,
    pub label: ConnectionLabel,
}

/// An HTTPS origin or a loopback HTTP origin.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ConnectionOrigin(url::Url);

/// A device list can include remote HTTP pairings so their owners can revoke them.
#[derive(Clone, Debug)]
pub struct StoredDeviceOrigin(url::Url);

/// A connection origin whose scheme is HTTPS.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpsConnectionOrigin(ConnectionOrigin);

impl HttpsConnectionOrigin {
    pub fn try_new(value: &str) -> Result<Self, ConnectionValueError> {
        Self::try_from(ConnectionOrigin::parse(value)?)
    }

    #[must_use]
    pub const fn as_origin(&self) -> &ConnectionOrigin {
        &self.0
    }

    #[must_use]
    pub fn into_origin(self) -> ConnectionOrigin {
        self.0
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<ConnectionOrigin> for HttpsConnectionOrigin {
    type Error = ConnectionValueError;

    fn try_from(value: ConnectionOrigin) -> Result<Self, Self::Error> {
        if !value.is_secure() {
            return Err(ConnectionValueError);
        }
        Ok(Self(value))
    }
}

#[derive(Debug, Error)]
#[error("the connection value is invalid")]
pub struct ConnectionValueError;

impl PairedDeviceId {
    pub fn parse(value: String) -> Result<Self, ConnectionValueError> {
        if value.len() != 32
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(ConnectionValueError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn from_credential(credential: &ConnectionCredential) -> Self {
        Self(credential.expose()[..32].to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ConnectionLabel {
    pub fn parse(mut value: String) -> Result<Self, ConnectionValueError> {
        crate::text::trim(&mut value);
        if value.is_empty() || value.chars().count() > 80 || value.chars().any(char::is_control) {
            return Err(ConnectionValueError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl StoredDeviceOrigin {
    pub fn parse(value: &str) -> Result<Self, ConnectionValueError> {
        if value.len() > 256 {
            return Err(ConnectionValueError);
        }
        let url = url::Url::parse(value).map_err(|_| ConnectionValueError)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(ConnectionValueError);
        }
        Ok(Self(url))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }
}

impl TryFrom<StoredDeviceOrigin> for ConnectionOrigin {
    type Error = ConnectionValueError;

    fn try_from(origin: StoredDeviceOrigin) -> Result<Self, Self::Error> {
        let url = origin.0;
        if url.scheme() == "http" {
            let loopback = match url.host().ok_or(ConnectionValueError)? {
                url::Host::Ipv4(address) => address.is_loopback(),
                url::Host::Ipv6(address) => IpAddr::V6(address).to_canonical().is_loopback(),
                url::Host::Domain(name) => {
                    let name = name.strip_suffix('.').unwrap_or(name);
                    name == "localhost" || name.ends_with(".localhost")
                }
            };
            if !loopback {
                return Err(ConnectionValueError);
            }
        }
        Ok(Self(url))
    }
}

impl ConnectionOrigin {
    pub fn parse(value: &str) -> Result<Self, ConnectionValueError> {
        Self::try_from(StoredDeviceOrigin::parse(value)?)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }

    #[must_use]
    pub fn is_secure(&self) -> bool {
        self.0.scheme() == "https"
    }

    #[must_use]
    pub fn authority(&self) -> &str {
        &self.0[url::Position::BeforeHost..url::Position::AfterPort]
    }

    #[must_use]
    pub fn host(&self) -> &str {
        self.0.host_str().unwrap_or_default()
    }

    /// Returns the host when it is a DNS name rather than an IP address.
    #[must_use]
    pub fn domain(&self) -> Option<&str> {
        self.0.domain()
    }

    /// Returns the origin with this scheme at `authority`, such as another host a page calls.
    ///
    /// # Errors
    ///
    /// Returns an error when `authority` is not a host with an optional port.
    pub fn with_authority(&self, authority: &str) -> Result<Self, ConnectionValueError> {
        Self::parse(&format!("{}://{authority}", self.0.scheme()))
    }
}

/// What a server answers about the credential a caller sent, with the facts a client checks as
/// it connects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConnectionAuthentication {
    pub access: ConnectionAuthenticationAccess,
    /// The server's wire contract fingerprint; absent from servers that predate it.
    pub wire_contract: Option<String>,
    /// The largest file an upload may send; absent from servers that predate it.
    pub upload_size_bytes_max: Option<u64>,
    /// The commit the server was built from; absent from builds that recorded none and from
    /// servers that predate it.
    pub server_build: Option<build_identity::BuildIdentity>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConnectionAuthenticationAccess {
    /// The caller sent no credential the server accepts.
    Unauthenticated,
    Authenticated {
        /// The paired device the credential belongs to; absent for the host credential.
        device: Option<PairedDeviceId>,
        /// The serving machine; absent from servers that predate machine names.
        machine: Option<crate::MachineName>,
        /// The other boxes of the serving machine's joined workspace; empty from servers that
        /// predate it.
        workspace_peers: Vec<WorkspaceGateway>,
        /// What holds the serving machine's sleep off; empty from servers that predate it.
        sleep_holds: crate::sleep_hold::SleepHolds,
        /// The page that wakes the workspace's computers while none of them answers, as the
        /// serving machine's configuration names it.
        wake_relay: Option<wake_relay::WakeRelay>,
        /// Whether the paired device must unlock with its passcode; absent from servers that
        /// predate passcodes. Only `NotRequired` without `cleared_at` comes without `device`.
        lock: Option<DeviceLockState>,
    },
    /// The caller's paired device has a passcode, and the request carried no unlock token the
    /// server accepts, so the server answers nothing else until it unlocks.
    Locked {
        device: PairedDeviceId,
        machine: crate::MachineName,
        /// Also offered while locked, since waking a computer reveals nothing.
        wake_relay: Option<wake_relay::WakeRelay>,
    },
}

/// Whether an authenticated caller's paired device must unlock with its passcode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceLockState {
    /// The serving machine holds no passcode for the device, or the caller is the host.
    NotRequired {
        /// When the device's passcode was last cleared on the serving machine, while it keeps
        /// that record.
        cleared_at: Option<jiff::Timestamp>,
    },
    /// The device has a passcode, and the request carried an unlock token the server accepts.
    Unlocked,
}

/// A box that serves the same workspace as the one answering, which a client may call instead.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceGateway {
    pub machine: crate::MachineName,
    /// Where the box serves the app, absent until it announced it to the answering box.
    pub origin: Option<HttpsConnectionOrigin>,
    /// Whether the answering box can wake this box now.
    pub wake: crate::RemoteHostWake,
}

#[derive(Clone, Debug)]
pub struct PairedDevice<Origin = ConnectionOrigin> {
    pub id: PairedDeviceId,
    pub label: ConnectionLabel,
    pub origin: Origin,
    pub created_at: i64,
    /// Whether the device must unlock with its passcode.
    pub passcode_required: bool,
}

/// URL fragment parameter that carries a pairing code to the browser.
pub const PAIRING_URL_FRAGMENT_PARAMETER: &str = "pair";

/// URL fragment parameter that carries a pairing code the page spends at once to pair its own
/// browser, as the links `mimux connect` and `mimux demo` open do.
pub const SETUP_URL_FRAGMENT_PARAMETER: &str = "setup";

/// One-use pairing code issued for one connection origin.
#[derive(Clone, Debug)]
pub struct PairingGrant {
    pub origin: ConnectionOrigin,
    pub credential: PairingCredential,
    pub expires_at_unix_seconds: i64,
}

impl PairingGrant {
    /// Link that opens `origin` with the code filled in, as printed and encoded in QR codes.
    #[must_use]
    pub fn url(&self) -> String {
        format!(
            "{}/#{PAIRING_URL_FRAGMENT_PARAMETER}={}",
            self.origin.as_str(),
            self.credential.expose()
        )
    }
}

/// Splits a link produced by [`PairingGrant::url`] into its origin and pairing code.
///
/// # Errors
///
/// Returns an error when `url` is not an origin followed by a pairing-code fragment.
pub fn parse_pairing_url(
    url: &str,
) -> Result<(ConnectionOrigin, PairingCredential), ConnectionValueError> {
    let (origin, credential) = url
        .split_once(&format!("/#{PAIRING_URL_FRAGMENT_PARAMETER}="))
        .ok_or(ConnectionValueError)?;
    Ok((
        ConnectionOrigin::parse(origin)?,
        PairingCredential::parse(credential.to_owned()).map_err(|_| ConnectionValueError)?,
    ))
}

/// Committed state of one issued pairing code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingState {
    Pending {
        expires_at_unix_seconds: i64,
    },
    Paired {
        device_id: PairedDeviceId,
        label: ConnectionLabel,
    },
    Expired,
    /// The code was replaced by a newer code or never existed.
    Unavailable,
}

/// Longest time one `mimux tailscale` invocation may spend on all of its `tailscale` calls.
///
/// The server stops the CLI shortly after this budget, so its typed timeout still reaches a
/// browser whose request deadline is longer.
pub const TAILSCALE_CLI_DURATION_MAX: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub enum TailscaleAccess {
    Enabled(HttpsConnectionOrigin),
    Available,
    Conflict(String),
    Unavailable(TailscaleUnavailable),
}

/// What `mimux tailscale` reports of the Serve mapping: the access, and the addresses Tailscale
/// gave this machine, which it lists while Serve maps Mimux.
#[derive(Clone, Debug)]
pub struct TailscaleServeReport {
    pub access: TailscaleAccess,
    pub node_addresses: TailscaleNodeAddresses,
}

impl From<TailscaleAccess> for TailscaleServeReport {
    /// A report that lists no addresses, as one of a state other than enabled.
    fn from(access: TailscaleAccess) -> Self {
        Self {
            access,
            node_addresses: TailscaleNodeAddresses::default(),
        }
    }
}

/// This machine's own Tailscale addresses as Tailscale reports them, each once, in the order
/// reported, at most [`Self::COUNT_MAX`] of them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TailscaleNodeAddresses(Vec<IpAddr>);

impl TailscaleNodeAddresses {
    /// Tailscale gives a node one address of each family; the cap only bounds what one report
    /// can have the server listen on, with room for a node that gets more.
    pub const COUNT_MAX: usize = 4;

    /// Keeps the first [`Self::COUNT_MAX`] distinct addresses of `reported`.
    #[must_use]
    pub fn from_reported(reported: impl IntoIterator<Item = IpAddr>) -> Self {
        let mut addresses = Vec::with_capacity(Self::COUNT_MAX);
        for address in reported {
            if addresses.len() == Self::COUNT_MAX {
                break;
            }
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        Self(addresses)
    }

    #[must_use]
    pub fn as_slice(&self) -> &[IpAddr] {
        &self.0
    }
}

#[derive(Clone, Debug, Error)]
#[error("{message}")]
pub struct TailscaleUnavailable {
    pub reason: TailscaleUnavailableReason,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailscaleUnavailableReason {
    NotInstalled,
    NotConnected,
    NodeMissing,
    DnsUnavailable,
    HttpsUnavailable,
    VersionUnsupported,
    CommandFailed,
    CommandTimedOut,
    CliIncompatible,
}

impl TailscaleUnavailableReason {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NotInstalled => "not_installed",
            Self::NotConnected => "not_connected",
            Self::NodeMissing => "node_missing",
            Self::DnsUnavailable => "dns_unavailable",
            Self::HttpsUnavailable => "https_unavailable",
            Self::VersionUnsupported => "version_unsupported",
            Self::CommandFailed => "command_failed",
            Self::CommandTimedOut => "command_timed_out",
            Self::CliIncompatible => "cli_incompatible",
        }
    }

    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "not_installed" => Some(Self::NotInstalled),
            "not_connected" => Some(Self::NotConnected),
            "node_missing" => Some(Self::NodeMissing),
            "dns_unavailable" => Some(Self::DnsUnavailable),
            "https_unavailable" => Some(Self::HttpsUnavailable),
            "version_unsupported" => Some(Self::VersionUnsupported),
            "command_failed" => Some(Self::CommandFailed),
            "command_timed_out" => Some(Self::CommandTimedOut),
            "cli_incompatible" => Some(Self::CliIncompatible),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_node_addresses_keep_the_first_few_distinct_ones_in_order() {
        let reported: Vec<IpAddr> = [
            "fd7a:115c:a1e0::5",
            "100.64.0.5",
            "fd7a:115c:a1e0::5",
            "100.64.0.6",
            "100.64.0.7",
            "100.64.0.8",
        ]
        .into_iter()
        .map(|address| address.parse().unwrap())
        .collect();
        let addresses = TailscaleNodeAddresses::from_reported(reported.clone());
        assert_eq!(
            addresses.as_slice(),
            [reported[0], reported[1], reported[3], reported[4]]
        );
    }

    #[test]
    fn pairing_urls_round_trip_and_reject_other_links() {
        let grant = PairingGrant {
            origin: ConnectionOrigin::parse("http://127.0.0.1:7681").unwrap(),
            credential: PairingCredential::parse("123456".to_owned()).unwrap(),
            expires_at_unix_seconds: 0,
        };
        assert_eq!(grant.url(), "http://127.0.0.1:7681/#pair=123456");
        let (origin, credential) = parse_pairing_url(&grant.url()).unwrap();
        assert_eq!(origin, grant.origin);
        assert_eq!(credential.expose(), "123456");
        for url in [
            "http://127.0.0.1:7681/",
            "http://127.0.0.1:7681/#pair=12345",
            "http://192.0.2.8:7682/#pair=123456",
            "not an origin/#pair=123456",
        ] {
            assert!(parse_pairing_url(url).is_err());
        }
    }

    #[test]
    fn connections_require_https_outside_loopback() {
        for address in [
            "https://desk.example",
            "https://192.0.2.8:443",
            "http://127.0.0.2:7681",
            "http://[::1]:7681",
            "http://[::ffff:127.0.0.1]:7681",
            "http://localhost",
            "http://desk.LOCALHOST.:7681",
        ] {
            assert!(ConnectionOrigin::parse(address).is_ok(), "{address}");
        }
        for address in [
            "http://192.168.1.20:7682",
            "http://[fd00::1]",
            "http://[::ffff:192.0.2.8]",
            "http://localhost.example",
            "http://notlocalhost",
            "http://127.0.0.1.example",
            "http://desk.example",
        ] {
            assert!(ConnectionOrigin::parse(address).is_err(), "{address}");
        }
        let local = ConnectionOrigin::parse("http://localhost").unwrap();
        assert!(local.with_authority("192.0.2.8:7682").is_err());
        assert!(HttpsConnectionOrigin::try_from(local).is_err());
    }

    #[test]
    fn origins_change_authority_without_accepting_paths_or_users() {
        let page = ConnectionOrigin::parse("https://desktop.example.ts.net").unwrap();
        assert_eq!(
            page.with_authority("laptop.example.ts.net:8443")
                .unwrap()
                .as_str(),
            "https://laptop.example.ts.net:8443"
        );
        for authority in ["laptop.example/path", "user@laptop.example", ""] {
            assert!(page.with_authority(authority).is_err(), "{authority}");
        }
    }

    #[test]
    fn host_credential_requires_owner_only_permissions_and_one_credential() {
        let credential = "a".repeat(64);
        for mode in [None, Some(0o100_600), Some(0o100_400), Some(0o100_700)] {
            assert!(HostCredentialFile::decode(mode, credential.clone()).is_ok());
        }
        for mode in [0o100_640, 0o100_604, 0o100_660] {
            assert!(matches!(
                HostCredentialFile::decode(Some(mode), credential.clone()),
                Err(HostCredentialError::SharedPermissions)
            ));
        }
        for contents in [
            format!("{credential}a"),
            format!("{credential}\n"),
            String::new(),
        ] {
            assert!(matches!(
                HostCredentialFile::decode(Some(0o600), contents),
                Err(HostCredentialError::Invalid(_))
            ));
        }
    }
}
