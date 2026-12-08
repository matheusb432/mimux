//! The computers Mimux's Android app wakes: the list a box writes onto the phone and the app reads,
//! and how a box builds it from its configuration.

use std::{
    collections::HashSet,
    fmt::{self, Display, Formatter},
    net::{IpAddr, Ipv4Addr},
};

use thiserror::Error;

use crate::{RemoteHost, RemoteHostWakeTarget, connections::HttpsConnectionOrigin};

/// The longest host name DNS carries.
const HOST_NAME_LENGTH_MAX: usize = 253;

/// A computer's name in the list, without surrounding whitespace and not blank.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PhoneComputerName(String);

/// Which icon the app draws for a computer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PhoneComputerKind {
    #[default]
    Desktop,
    Laptop,
}

/// An IP address or a host name, such as a tailnet name, without a port.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeAddress(String);

/// The addresses the app looks for a computer at, at least one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeAddresses(Vec<ProbeAddress>);

/// One computer of the list: how the app names and draws it, how to wake it, and where to look for
/// it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhoneComputer {
    pub name: PhoneComputerName,
    pub kind: PhoneComputerKind,
    pub wake: RemoteHostWakeTarget,
    pub addresses: ProbeAddresses,
}

/// The computers on a phone, in the list's order, each name once, and the pages whose sessions the
/// phone's wake relay admits, when the list names them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PhoneComputerList {
    computers: Vec<PhoneComputer>,
    page_origins: Option<Vec<HttpsConnectionOrigin>>,
}

#[derive(Debug, Eq, PartialEq, Error)]
#[error("computer {position} of the list repeats the name {name}")]
pub struct RepeatedPhoneComputerName {
    /// Counted from 1.
    pub position: usize,
    pub name: PhoneComputerName,
}

/// A computer as a box's configuration gives it: its host's name, its wake target, and the
/// addresses found for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfiguredPhoneComputer {
    pub name: PhoneComputerName,
    pub wake: RemoteHostWakeTarget,
    pub addresses: ProbeAddresses,
}

impl PhoneComputerName {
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

impl From<&RemoteHost> for PhoneComputerName {
    fn from(host: &RemoteHost) -> Self {
        Self(host.as_ref().to_owned())
    }
}

impl Display for PhoneComputerName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl ProbeAddress {
    /// The address, or `None` for text that is neither an IP address nor a host name.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let is_host_name = || {
            text.len() <= HOST_NAME_LENGTH_MAX
                && text.split('.').all(|label| {
                    !label.is_empty()
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                })
        };
        (text.parse::<IpAddr>().is_ok() || is_host_name()).then(|| Self(text.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<IpAddr> for ProbeAddress {
    fn from(address: IpAddr) -> Self {
        Self(address.to_string())
    }
}

impl ProbeAddresses {
    /// The addresses, or `None` when there are none.
    #[must_use]
    pub fn new(addresses: Vec<ProbeAddress>) -> Option<Self> {
        (!addresses.is_empty()).then_some(Self(addresses))
    }

    /// Where a phone looks for a configured host's machine: its address on its home network, then
    /// its Tailscale address, or without one the name the host's SSH configuration connects to.
    #[must_use]
    pub fn for_configured_host(
        home_address: Option<Ipv4Addr>,
        tailnet_address: Option<IpAddr>,
        ssh_hostname: Option<&str>,
    ) -> Option<Self> {
        let remote = tailnet_address
            .map(ProbeAddress::from)
            .or_else(|| ssh_hostname.and_then(ProbeAddress::new));
        Self::new(
            home_address
                .map(|address| ProbeAddress::from(IpAddr::V4(address)))
                .into_iter()
                .chain(remote)
                .collect(),
        )
    }

    #[must_use]
    pub fn as_slice(&self) -> &[ProbeAddress] {
        &self.0
    }
}

impl PhoneComputerList {
    /// The list of `computers` in their order, refusing a name given twice.
    pub fn try_new(computers: Vec<PhoneComputer>) -> Result<Self, RepeatedPhoneComputerName> {
        let mut names = HashSet::with_capacity(computers.len());
        for (index, computer) in computers.iter().enumerate() {
            if !names.insert(&computer.name) {
                return Err(RepeatedPhoneComputerName {
                    position: index + 1,
                    name: computer.name.clone(),
                });
            }
        }
        Ok(Self {
            computers,
            page_origins: None,
        })
    }

    /// The list naming `page_origins` as the pages whose sessions the relay admits.
    #[must_use]
    pub fn with_page_origins(self, page_origins: Vec<HttpsConnectionOrigin>) -> Self {
        Self {
            page_origins: Some(page_origins),
            ..self
        }
    }

    #[must_use]
    pub fn computers(&self) -> &[PhoneComputer] {
        &self.computers
    }

    /// The pages whose sessions the relay admits, or `None` when the list names none, which leaves
    /// the rule to the relay.
    #[must_use]
    pub fn page_origins(&self) -> Option<&[HttpsConnectionOrigin]> {
        self.page_origins.as_deref()
    }

    #[must_use]
    pub fn get(&self, name: &PhoneComputerName) -> Option<&PhoneComputer> {
        self.computers
            .iter()
            .find(|computer| computer.name == *name)
    }

    /// The list to write onto a phone whose list is `present`: the `configured` computers in their
    /// order and no others, each with the kind the present list gives a computer of its name, as
    /// the configuration gives none.
    pub fn written_over(
        configured: Vec<ConfiguredPhoneComputer>,
        present: Option<&Self>,
    ) -> Result<Self, RepeatedPhoneComputerName> {
        Self::try_new(
            configured
                .into_iter()
                .map(|configured| PhoneComputer {
                    kind: present
                        .and_then(|present| present.get(&configured.name))
                        .map_or_else(PhoneComputerKind::default, |computer| computer.kind),
                    name: configured.name,
                    wake: configured.wake,
                    addresses: configured.addresses,
                })
                .collect(),
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::wake_on_lan::MacAddress;

    const HOME_GATEWAY: MacAddress = MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x01]);

    fn name(text: &str) -> PhoneComputerName {
        PhoneComputerName::new(text).unwrap()
    }

    fn wake(last_octet: u8) -> RemoteHostWakeTarget {
        RemoteHostWakeTarget {
            mac: MacAddress::from_octets([0x02, 0, 0, 0, 0, last_octet]),
            home_gateway_mac: HOME_GATEWAY,
        }
    }

    fn addresses(texts: &[&str]) -> ProbeAddresses {
        ProbeAddresses::new(
            texts
                .iter()
                .map(|text| ProbeAddress::new(text).unwrap())
                .collect(),
        )
        .unwrap()
    }

    fn configured(text: &str, last_octet: u8) -> ConfiguredPhoneComputer {
        ConfiguredPhoneComputer {
            name: name(text),
            wake: wake(last_octet),
            addresses: addresses(&[&format!("{text}.test")]),
        }
    }

    fn listed(text: &str, kind: PhoneComputerKind, last_octet: u8) -> PhoneComputer {
        PhoneComputer {
            name: name(text),
            kind,
            wake: wake(last_octet),
            addresses: addresses(&["192.168.1.10"]),
        }
    }

    fn names(list: &PhoneComputerList) -> Vec<&str> {
        list.computers()
            .iter()
            .map(|computer| computer.name.as_str())
            .collect()
    }

    #[test]
    fn a_write_holds_only_the_configured_computers_each_with_the_kind_the_phone_gave_its_name() {
        let present = PhoneComputerList::try_new(vec![
            listed("desk", PhoneComputerKind::Desktop, 0x0a),
            listed("notebook", PhoneComputerKind::Laptop, 0x0b),
        ])
        .unwrap();

        let written = PhoneComputerList::written_over(
            vec![configured("notebook", 0x0c), configured("server", 0x0d)],
            Some(&present),
        )
        .unwrap();

        assert_eq!(names(&written), ["notebook", "server"]);
        let notebook = &written.computers()[0];
        assert_eq!(notebook.kind, PhoneComputerKind::Laptop);
        assert_eq!(
            notebook.wake,
            wake(0x0c),
            "the configuration's wake target wins"
        );
        assert_eq!(notebook.addresses, addresses(&["notebook.test"]));
        assert_eq!(written.computers()[1].kind, PhoneComputerKind::Desktop);
        assert_eq!(
            PhoneComputerList::written_over(vec![configured("notebook", 0x0c)], None)
                .unwrap()
                .computers()[0]
                .kind,
            PhoneComputerKind::Desktop
        );
    }

    #[test]
    fn a_list_refuses_a_repeated_name_with_its_position() {
        assert_eq!(
            PhoneComputerList::try_new(vec![
                listed("desk", PhoneComputerKind::Desktop, 0x0a),
                listed("desk", PhoneComputerKind::Laptop, 0x0b),
            ]),
            Err(RepeatedPhoneComputerName {
                position: 2,
                name: name("desk")
            })
        );
    }

    #[test]
    fn a_configured_host_is_looked_for_at_home_then_on_the_tailnet_or_else_at_its_ssh_hostname() {
        let home = Some(Ipv4Addr::new(192, 168, 1, 10));
        let tailnet = Some(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 9)));

        assert_eq!(
            ProbeAddresses::for_configured_host(home, tailnet, Some("desk")),
            Some(addresses(&["192.168.1.10", "100.64.0.9"]))
        );
        assert_eq!(
            ProbeAddresses::for_configured_host(None, None, Some("desk.example.ts.net")),
            Some(addresses(&["desk.example.ts.net"]))
        );
        assert_eq!(
            ProbeAddresses::for_configured_host(home, None, Some("user@desk")),
            Some(addresses(&["192.168.1.10"])),
            "a hostname the phone cannot look up is left out"
        );
        assert_eq!(ProbeAddresses::for_configured_host(None, None, None), None);
    }

    #[test]
    fn a_probe_address_is_an_ip_address_or_a_host_name() {
        for valid in [
            "192.168.1.10",
            "fd7a:115c::1",
            "desk",
            "desk.example.ts.net",
            "rig-2",
        ] {
            assert!(ProbeAddress::new(valid).is_some(), "{valid}");
        }
        for invalid in [
            "",
            "desk:22",
            "-desk",
            "desk-",
            "a..b",
            "desk name",
            "http://desk",
        ] {
            assert!(ProbeAddress::new(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn a_name_is_trimmed_and_not_blank() {
        assert_eq!(name("  desk ").as_str(), "desk");
        assert_eq!(PhoneComputerName::new(" \t"), None);
    }
}
