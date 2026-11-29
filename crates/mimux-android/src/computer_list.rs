//! The phone's computer list: the file in the app's external storage that names the computers the
//! app wakes, which adb can write without root, and the typed list it parses into.

use std::{
    collections::HashSet,
    fs, io,
    net::IpAddr,
    path::{Path, PathBuf},
};

use mimux_models::{RemoteHostWakeTarget, wake_on_lan::MacAddressError};
use serde::Deserialize;

use crate::{home::ComputerName, screens::ComputerKind};

/// The computers on this phone, in the file's order, each name once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComputerList(Vec<ListedComputer>);

/// One computer of the list: how the home screen names and draws it, how to wake it, and where to
/// look for it.
#[derive(Clone, Debug, PartialEq)]
pub struct ListedComputer {
    pub name: ComputerName,
    pub kind: ComputerKind,
    pub wake: RemoteHostWakeTarget,
    pub addresses: ProbeAddresses,
}

/// The addresses the app looks for a computer at, at least one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeAddresses(Vec<ProbeAddress>);

/// An IP address or a host name, such as a tailnet name, without a port.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeAddress(String);

/// The longest host name DNS carries.
const HOST_NAME_LENGTH_MAX: usize = 253;

impl ComputerList {
    /// Parses the list file's TOML: one `[[computers]]` table per computer. Keys the app does not
    /// know are ignored, so a newer writer's additions leave an older app working.
    pub fn from_toml(text: &str) -> Result<Self, ComputerListError> {
        let raw: RawComputerList = toml::from_str(text).map_err(ComputerListError::Syntax)?;
        let mut names = HashSet::new();
        let mut computers = Vec::with_capacity(raw.computers.len());
        for (index, raw) in raw.computers.into_iter().enumerate() {
            let invalid = |problem| ComputerListError::Computer {
                position: index + 1,
                problem,
            };
            let computer = raw.parse().map_err(invalid)?;
            if !names.insert(computer.name.as_str().to_owned()) {
                return Err(invalid(ListedComputerError::RepeatedName(
                    computer.name.as_str().to_owned(),
                )));
            }
            computers.push(computer);
        }
        Ok(Self(computers))
    }

    #[must_use]
    pub fn computers(&self) -> &[ListedComputer] {
        &self.0
    }
}

impl ProbeAddresses {
    #[must_use]
    pub fn as_slice(&self) -> &[ProbeAddress] {
        &self.0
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

#[derive(Debug, thiserror::Error)]
pub enum ComputerListError {
    #[error("the computer list is not valid TOML: {0}")]
    Syntax(#[source] toml::de::Error),
    #[error("computer {position} of the list {problem}")]
    Computer {
        position: usize,
        problem: ListedComputerError,
    },
}

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum ListedComputerError {
    #[error("has a blank name")]
    BlankName,
    #[error("repeats the name {0:?}")]
    RepeatedName(String),
    #[error("has the kind {0:?}, which is neither \"desktop\" nor \"laptop\"")]
    UnknownKind(String),
    #[error("has a malformed `mac`: {0}")]
    Mac(#[source] MacAddressError),
    #[error("has a malformed `home_gateway_mac`: {0}")]
    HomeGatewayMac(#[source] MacAddressError),
    #[error("has no `addresses` to look for it at")]
    NoAddresses,
    #[error("has the address {0:?}, which is neither an IP address nor a host name")]
    Address(String),
}

#[derive(Deserialize)]
struct RawComputerList {
    #[serde(default)]
    computers: Vec<RawComputer>,
}

#[derive(Deserialize)]
struct RawComputer {
    name: String,
    kind: Option<String>,
    mac: String,
    home_gateway_mac: String,
    addresses: Vec<String>,
}

impl RawComputer {
    fn parse(self) -> Result<ListedComputer, ListedComputerError> {
        let name = ComputerName::new(&self.name).ok_or(ListedComputerError::BlankName)?;
        let kind = match self.kind.as_deref() {
            None | Some("desktop") => ComputerKind::Desktop,
            Some("laptop") => ComputerKind::Laptop,
            Some(other) => return Err(ListedComputerError::UnknownKind(other.to_owned())),
        };
        let wake = RemoteHostWakeTarget {
            mac: self.mac.parse().map_err(ListedComputerError::Mac)?,
            home_gateway_mac: self
                .home_gateway_mac
                .parse()
                .map_err(ListedComputerError::HomeGatewayMac)?,
        };
        if self.addresses.is_empty() {
            return Err(ListedComputerError::NoAddresses);
        }
        let addresses = self
            .addresses
            .into_iter()
            .map(|text| ProbeAddress::new(&text).ok_or(ListedComputerError::Address(text)))
            .collect::<Result<_, _>>()?;
        Ok(ListedComputer {
            name,
            kind,
            wake,
            addresses: ProbeAddresses(addresses),
        })
    }
}

/// The computer list's file, in the app's external files directory, where adb can write it.
#[derive(Clone, Debug)]
pub struct ComputerListFile {
    path: PathBuf,
}

impl ComputerListFile {
    pub const FILE_NAME: &str = "computers.toml";

    #[must_use]
    pub fn in_directory(directory: &Path) -> Self {
        Self {
            path: directory.join(Self::FILE_NAME),
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The list, or `None` when the phone has no list file.
    pub fn load(&self) -> Result<Option<ComputerList>, LoadComputerListError> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(Some(ComputerList::from_toml(&text)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(LoadComputerListError::Read(error)),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoadComputerListError {
    #[error("cannot read the computer list: {0}")]
    Read(#[source] io::Error),
    #[error(transparent)]
    Invalid(#[from] ComputerListError),
}

#[cfg(test)]
mod tests {
    use super::{ComputerList, ComputerListError, ListedComputerError, ProbeAddress};
    use crate::screens::ComputerKind;

    const TWO_COMPUTERS: &str = r#"
[[computers]]
name = "desk"
mac = "02:00:00:00:00:0a"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["192.168.1.10", "desk"]

[[computers]]
name = "notebook"
kind = "laptop"
mac = "02-00-00-00-00-0B"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["notebook.example.ts.net"]
written_by = "a newer installer"
"#;

    fn problem(text: &str) -> ListedComputerError {
        let problem = match ComputerList::from_toml(text) {
            Err(ComputerListError::Computer { problem, .. }) => Some(problem),
            _ => None,
        };
        problem.unwrap()
    }

    fn computer(fields: &str) -> String {
        format!("[[computers]]\n{fields}\n")
    }

    const VALID_FIELDS: &str =
        "mac = \"02:00:00:00:00:0a\"\nhome_gateway_mac = \"02:00:00:00:00:01\"";

    #[test]
    fn a_list_parses_into_its_computers_in_order_ignoring_unknown_keys() {
        let list = ComputerList::from_toml(TWO_COMPUTERS).unwrap();

        assert_eq!(list.computers().len(), 2);
        let (desk, notebook) = (&list.computers()[0], &list.computers()[1]);
        assert_eq!(desk.name.as_str(), "desk");
        assert_eq!(desk.kind, ComputerKind::Desktop, "desktop is the default");
        assert_eq!(desk.wake.mac.to_string(), "02:00:00:00:00:0a");
        assert_eq!(desk.wake.home_gateway_mac.to_string(), "02:00:00:00:00:01");
        let addresses = desk
            .addresses
            .as_slice()
            .iter()
            .map(ProbeAddress::as_str)
            .collect::<Vec<_>>();
        assert_eq!(addresses, ["192.168.1.10", "desk"]);
        assert_eq!(notebook.kind, ComputerKind::Laptop);
        assert_eq!(notebook.wake.mac.to_string(), "02:00:00:00:00:0b");
    }

    #[test]
    fn an_empty_file_lists_no_computers() {
        assert_eq!(
            ComputerList::from_toml("").unwrap(),
            ComputerList::default()
        );
    }

    #[test]
    fn a_computer_with_a_bad_field_is_refused_with_its_position() {
        let text = format!(
            "{}{}",
            computer(&format!(
                "name = \"desk\"\n{VALID_FIELDS}\naddresses = [\"desk\"]"
            )),
            computer(&format!(
                "name = \"desk\"\n{VALID_FIELDS}\naddresses = [\"desk\"]"
            )),
        );
        assert!(matches!(
            ComputerList::from_toml(&text),
            Err(ComputerListError::Computer { position: 2, problem: ListedComputerError::RepeatedName(name) })
                if name == "desk"
        ));

        let with = |fields: &str| computer(fields);
        assert_eq!(
            problem(&with(&format!(
                "name = \" \"\n{VALID_FIELDS}\naddresses = [\"desk\"]"
            ))),
            ListedComputerError::BlankName
        );
        assert_eq!(
            problem(&with(&format!(
                "name = \"desk\"\nkind = \"phone\"\n{VALID_FIELDS}\naddresses = [\"desk\"]"
            ))),
            ListedComputerError::UnknownKind("phone".to_owned())
        );
        assert!(matches!(
            problem(&with(
                "name = \"desk\"\nmac = \"02:00:00\"\nhome_gateway_mac = \"02:00:00:00:00:01\"\naddresses = [\"desk\"]"
            )),
            ListedComputerError::Mac(_)
        ));
        assert!(matches!(
            problem(&with(
                "name = \"desk\"\nmac = \"02:00:00:00:00:0a\"\nhome_gateway_mac = \"router\"\naddresses = [\"desk\"]"
            )),
            ListedComputerError::HomeGatewayMac(_)
        ));
        assert_eq!(
            problem(&with(&format!(
                "name = \"desk\"\n{VALID_FIELDS}\naddresses = []"
            ))),
            ListedComputerError::NoAddresses
        );
        assert_eq!(
            problem(&with(&format!(
                "name = \"desk\"\n{VALID_FIELDS}\naddresses = [\"desk:22\"]"
            ))),
            ListedComputerError::Address("desk:22".to_owned())
        );
        assert!(matches!(
            ComputerList::from_toml("[[computers]]\nname = \"desk\"\n"),
            Err(ComputerListError::Syntax(_))
        ));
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
}
