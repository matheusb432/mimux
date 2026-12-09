//! The name setup and `connect` give this machine as `remote.name` when they prepare Mimux, since
//! the server does not start without one.

use std::fmt::{self, Display, Formatter};

use mimux_models::MachineName;

use crate::{config::UserConfig, error::Error};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MachineNameSource {
    Configured,
    Requested,
    HostName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MachineNameChoice {
    pub(crate) name: MachineName,
    pub(crate) source: MachineNameSource,
}

impl Display for MachineNameChoice {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "Machine name: {}", self.name)?;
        if self.source == MachineNameSource::HostName {
            formatter.write_str(
                " (from this computer's host name; `mimux setup --name NAME` renames it)",
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum MachineNameChoiceError {
    #[error(
        "`remote.name` is missing, and `remote.hosts` lists other machines, whose SSH aliases \
         must call this one by its name; pass `--name NAME` with the alias they use"
    )]
    PeersNeedName,
    #[error(
        "this computer's host name gives no usable machine name; pass `--name NAME`, such as \
         `--name desk`"
    )]
    NoUsableHostName,
}

/// A requested name wins over the configured one, which wins over the host name. The host name
/// only stands in while no other machine is listed, since their SSH aliases for this machine must
/// match its name, which a host name often does not.
pub(crate) fn choose(
    configured: Option<MachineName>,
    requested: Option<MachineName>,
    lists_remote_hosts: bool,
    host_name: Option<&str>,
) -> Result<MachineNameChoice, MachineNameChoiceError> {
    let (name, source) = match (requested, configured) {
        (Some(name), _) => (name, MachineNameSource::Requested),
        (None, Some(name)) => (name, MachineNameSource::Configured),
        (None, None) if lists_remote_hosts => return Err(MachineNameChoiceError::PeersNeedName),
        (None, None) => (
            host_name
                .and_then(MachineName::from_host_name)
                .ok_or(MachineNameChoiceError::NoUsableHostName)?,
            MachineNameSource::HostName,
        ),
    };
    Ok(MachineNameChoice { name, source })
}

/// Chooses without writing. A requested name skips reading the configured one, so it replaces a
/// malformed one too.
pub(crate) fn choose_for(
    configuration: &UserConfig,
    requested: Option<MachineName>,
) -> Result<MachineNameChoice, Error> {
    let configured = match requested {
        Some(_) => None,
        None => configuration.machine_name()?,
    };
    let host_name = gethostname::gethostname();
    choose(
        configured,
        requested,
        configuration.lists_remote_hosts(),
        host_name.to_str(),
    )
    .map_err(|error| Error::InvalidInvocation(error.to_string()))
}

/// Leaves a configuration that already names the machine `choice` untouched.
pub(crate) fn save(
    configuration: &mut UserConfig,
    choice: &MachineNameChoice,
) -> Result<(), Error> {
    if is_configured(configuration, &choice.name) {
        return Ok(());
    }
    configuration.save_machine_name(&choice.name)
}

/// A malformed `remote.name` names no machine.
pub(crate) fn is_configured(configuration: &UserConfig, name: &MachineName) -> bool {
    configuration
        .machine_name()
        .is_ok_and(|configured| configured.as_ref() == Some(name))
}

pub(crate) fn parse(value: &str) -> Result<MachineName, String> {
    MachineName::try_new(value.to_owned()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> MachineName {
        MachineName::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn a_requested_name_wins_over_the_configured_one_and_the_host_name() {
        let choice = choose(
            Some(name("desk")),
            Some(name("studio")),
            true,
            Some("Laptop"),
        );

        assert_eq!(
            choice,
            Ok(MachineNameChoice {
                name: name("studio"),
                source: MachineNameSource::Requested,
            })
        );
    }

    #[test]
    fn a_configured_name_stays_while_none_is_requested() {
        let choice = choose(Some(name("desk")), None, true, Some("Laptop"));

        assert_eq!(
            choice,
            Ok(MachineNameChoice {
                name: name("desk"),
                source: MachineNameSource::Configured,
            })
        );
    }

    #[test]
    fn the_host_name_names_a_machine_that_lists_no_other_machines() {
        let choice = choose(None, None, false, Some("Laptop.local")).unwrap();

        assert_eq!(
            choice,
            MachineNameChoice {
                name: name("laptop"),
                source: MachineNameSource::HostName,
            }
        );
        assert_eq!(
            choice.to_string(),
            "Machine name: laptop (from this computer's host name; `mimux setup --name NAME` \
             renames it)"
        );
    }

    #[test]
    fn listed_machines_or_an_unusable_host_name_need_a_requested_name() {
        assert_eq!(
            choose(None, None, true, Some("laptop")),
            Err(MachineNameChoiceError::PeersNeedName)
        );
        for host_name in [None, Some("--")] {
            assert_eq!(
                choose(None, None, false, host_name),
                Err(MachineNameChoiceError::NoUsableHostName)
            );
        }
    }
}
