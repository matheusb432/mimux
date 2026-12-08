//! The phone's computer list as TOML: one `[[computers]]` table per computer, which a box writes
//! onto the phone and Mimux's Android app reads.

use mimux_models::{
    RemoteHostWakeTarget,
    connections::HttpsConnectionOrigin,
    phone_computer_list::{
        PhoneComputer, PhoneComputerKind, PhoneComputerList, PhoneComputerName, ProbeAddress,
        ProbeAddresses,
    },
    wake_on_lan::MacAddressError,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum PhoneComputerListTomlError {
    #[error("the computer list is not valid TOML: {0}")]
    Syntax(#[source] toml::de::Error),
    #[error("computer {position} of the list {problem}")]
    Computer {
        position: usize,
        problem: PhoneComputerTomlError,
    },
    #[error("the list names the page origin {0:?}, which is not an HTTPS origin")]
    PageOrigin(String),
}

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum PhoneComputerTomlError {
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

const KIND_DESKTOP: &str = "desktop";
const KIND_LAPTOP: &str = "laptop";

#[derive(Deserialize, Serialize)]
struct RawComputerList {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page_origins: Option<Vec<String>>,
    #[serde(default)]
    computers: Vec<RawComputer>,
}

#[derive(Deserialize, Serialize)]
struct RawComputer {
    name: String,
    kind: Option<String>,
    mac: String,
    home_gateway_mac: String,
    addresses: Vec<String>,
}

/// Parses the list. Keys the reader does not know are ignored, so a newer writer's additions leave
/// an older app working.
pub fn phone_computer_list_from_toml(
    text: &str,
) -> Result<PhoneComputerList, PhoneComputerListTomlError> {
    let raw: RawComputerList = toml::from_str(text).map_err(PhoneComputerListTomlError::Syntax)?;
    let computers = raw
        .computers
        .into_iter()
        .enumerate()
        .map(|(index, raw)| {
            raw.parse()
                .map_err(|problem| PhoneComputerListTomlError::Computer {
                    position: index + 1,
                    problem,
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let list = PhoneComputerList::try_new(computers).map_err(|repeated| {
        PhoneComputerListTomlError::Computer {
            position: repeated.position,
            problem: PhoneComputerTomlError::RepeatedName(repeated.name.as_str().to_owned()),
        }
    })?;
    let Some(page_origins) = raw.page_origins else {
        return Ok(list);
    };
    let page_origins = page_origins
        .into_iter()
        .map(|text| {
            HttpsConnectionOrigin::try_new(&text)
                .map_err(|_| PhoneComputerListTomlError::PageOrigin(text))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(list.with_page_origins(page_origins))
}

/// The list as the app reads it, each computer's kind spelled out.
pub fn phone_computer_list_to_toml(list: &PhoneComputerList) -> Result<String, toml::ser::Error> {
    toml::to_string(&RawComputerList {
        page_origins: list.page_origins().map(|origins| {
            origins
                .iter()
                .map(|origin| origin.as_str().to_owned())
                .collect()
        }),
        computers: list.computers().iter().map(RawComputer::from).collect(),
    })
}

impl RawComputer {
    fn parse(self) -> Result<PhoneComputer, PhoneComputerTomlError> {
        let name = PhoneComputerName::new(&self.name).ok_or(PhoneComputerTomlError::BlankName)?;
        let kind = match self.kind.as_deref() {
            None | Some(KIND_DESKTOP) => PhoneComputerKind::Desktop,
            Some(KIND_LAPTOP) => PhoneComputerKind::Laptop,
            Some(other) => return Err(PhoneComputerTomlError::UnknownKind(other.to_owned())),
        };
        let wake = RemoteHostWakeTarget {
            mac: self.mac.parse().map_err(PhoneComputerTomlError::Mac)?,
            home_gateway_mac: self
                .home_gateway_mac
                .parse()
                .map_err(PhoneComputerTomlError::HomeGatewayMac)?,
        };
        let addresses = self
            .addresses
            .into_iter()
            .map(|text| ProbeAddress::new(&text).ok_or(PhoneComputerTomlError::Address(text)))
            .collect::<Result<Vec<_>, _>>()?;
        let addresses =
            ProbeAddresses::new(addresses).ok_or(PhoneComputerTomlError::NoAddresses)?;
        Ok(PhoneComputer {
            name,
            kind,
            wake,
            addresses,
        })
    }
}

impl From<&PhoneComputer> for RawComputer {
    fn from(computer: &PhoneComputer) -> Self {
        Self {
            name: computer.name.as_str().to_owned(),
            kind: Some(
                match computer.kind {
                    PhoneComputerKind::Desktop => KIND_DESKTOP,
                    PhoneComputerKind::Laptop => KIND_LAPTOP,
                }
                .to_owned(),
            ),
            mac: computer.wake.mac.to_string(),
            home_gateway_mac: computer.wake.home_gateway_mac.to_string(),
            addresses: computer
                .addresses
                .as_slice()
                .iter()
                .map(|address| address.as_str().to_owned())
                .collect(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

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

    const VALID_FIELDS: &str =
        "mac = \"02:00:00:00:00:0a\"\nhome_gateway_mac = \"02:00:00:00:00:01\"";

    fn computer(fields: &str) -> String {
        format!("[[computers]]\n{fields}\n")
    }

    fn problem(text: &str) -> PhoneComputerTomlError {
        let problem = match phone_computer_list_from_toml(text) {
            Err(PhoneComputerListTomlError::Computer { problem, .. }) => Some(problem),
            _ => None,
        };
        problem.unwrap()
    }

    #[test]
    fn a_list_parses_into_its_computers_in_order_ignoring_unknown_keys() {
        let list = phone_computer_list_from_toml(TWO_COMPUTERS).unwrap();

        assert_eq!(list.computers().len(), 2);
        let (desk, notebook) = (&list.computers()[0], &list.computers()[1]);
        assert_eq!(desk.name.as_str(), "desk");
        assert_eq!(
            desk.kind,
            PhoneComputerKind::Desktop,
            "desktop is the default"
        );
        assert_eq!(desk.wake.mac.to_string(), "02:00:00:00:00:0a");
        assert_eq!(desk.wake.home_gateway_mac.to_string(), "02:00:00:00:00:01");
        let addresses = desk
            .addresses
            .as_slice()
            .iter()
            .map(ProbeAddress::as_str)
            .collect::<Vec<_>>();
        assert_eq!(addresses, ["192.168.1.10", "desk"]);
        assert_eq!(notebook.kind, PhoneComputerKind::Laptop);
        assert_eq!(notebook.wake.mac.to_string(), "02:00:00:00:00:0b");
    }

    #[test]
    fn a_written_list_reads_back_as_the_same_list() {
        let list = phone_computer_list_from_toml(TWO_COMPUTERS).unwrap();

        let written = phone_computer_list_to_toml(&list).unwrap();

        assert_eq!(phone_computer_list_from_toml(&written).unwrap(), list);
        assert!(written.contains("kind = \"desktop\""), "{written}");
    }

    #[test]
    fn a_list_names_the_https_pages_its_relay_admits_and_refuses_any_other_origin() {
        let text = format!(
            "page_origins = [\"https://desk.example.ts.net\", \"https://notebook.example.ts.net:8443\"]\n{TWO_COMPUTERS}"
        );

        let list = phone_computer_list_from_toml(&text).unwrap();

        let origins = list
            .page_origins()
            .unwrap()
            .iter()
            .map(HttpsConnectionOrigin::as_str)
            .collect::<Vec<_>>();
        assert_eq!(
            origins,
            [
                "https://desk.example.ts.net",
                "https://notebook.example.ts.net:8443"
            ]
        );
        assert_eq!(list.computers().len(), 2);
        let written = phone_computer_list_to_toml(&list).unwrap();
        assert_eq!(phone_computer_list_from_toml(&written).unwrap(), list);
        let without = phone_computer_list_from_toml(TWO_COMPUTERS).unwrap();
        assert_eq!(without.page_origins(), None);
        assert!(
            !phone_computer_list_to_toml(&without)
                .unwrap()
                .contains("page_origins")
        );
        for refused in [
            "http://desk.example.ts.net",
            "https://desk.example.ts.net/relay",
            "desk",
        ] {
            assert!(
                matches!(
                    phone_computer_list_from_toml(&format!("page_origins = [\"{refused}\"]")),
                    Err(PhoneComputerListTomlError::PageOrigin(origin)) if origin == refused
                ),
                "{refused}"
            );
        }
    }

    #[test]
    fn an_empty_file_lists_no_computers() {
        assert_eq!(
            phone_computer_list_from_toml("").unwrap(),
            PhoneComputerList::default()
        );
    }

    #[test]
    fn a_computer_with_a_bad_field_is_refused_with_its_position() {
        let desk = computer(&format!(
            "name = \"desk\"\n{VALID_FIELDS}\naddresses = [\"desk\"]"
        ));
        assert!(matches!(
            phone_computer_list_from_toml(&format!("{desk}{desk}")),
            Err(PhoneComputerListTomlError::Computer { position: 2, problem: PhoneComputerTomlError::RepeatedName(name) })
                if name == "desk"
        ));
        assert_eq!(
            problem(&computer(&format!(
                "name = \"  \"\n{VALID_FIELDS}\naddresses = [\"desk\"]"
            ))),
            PhoneComputerTomlError::BlankName
        );
        assert_eq!(
            problem(&computer(&format!(
                "name = \"desk\"\nkind = \"phone\"\n{VALID_FIELDS}\naddresses = [\"desk\"]"
            ))),
            PhoneComputerTomlError::UnknownKind("phone".to_owned())
        );
        assert!(matches!(
            problem(&computer(
                "name = \"desk\"\nmac = \"02:00:00\"\nhome_gateway_mac = \"02:00:00:00:00:01\"\naddresses = [\"desk\"]"
            )),
            PhoneComputerTomlError::Mac(_)
        ));
        assert!(matches!(
            problem(&computer(
                "name = \"desk\"\nmac = \"02:00:00:00:00:0a\"\nhome_gateway_mac = \"router\"\naddresses = [\"desk\"]"
            )),
            PhoneComputerTomlError::HomeGatewayMac(_)
        ));
        assert_eq!(
            problem(&computer(&format!(
                "name = \"desk\"\n{VALID_FIELDS}\naddresses = []"
            ))),
            PhoneComputerTomlError::NoAddresses
        );
        assert_eq!(
            problem(&computer(&format!(
                "name = \"desk\"\n{VALID_FIELDS}\naddresses = [\"desk:22\"]"
            ))),
            PhoneComputerTomlError::Address("desk:22".to_owned())
        );
        assert!(matches!(
            phone_computer_list_from_toml("[[computers]]\nname = \"desk\"\n"),
            Err(PhoneComputerListTomlError::Syntax(_))
        ));
    }
}
