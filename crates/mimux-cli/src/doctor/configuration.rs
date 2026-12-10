//! The configuration as the CLI and the server read it, and this machine's name in it.

use std::path::Path;

use mimux_models::{MachineName, connections::ConfiguredServerPort};
use mimux_wire::server_doctor::ServerDoctorReport;

use super::report::{Check, CheckId};
use crate::{config::UserConfigLoadError, error::Error};

/// The port the checks inspect, and what is wrong with `MIMUX_PORT` when it names none.
pub(super) struct PortChoice {
    pub(super) port: ConfiguredServerPort,
    pub(super) environment_problem: Option<String>,
}

/// The port other commands would use, or without an unusable `MIMUX_PORT` the one they would
/// use once it is fixed.
pub(super) fn choose_port(
    flag: Option<ConfiguredServerPort>,
    environment: Option<&str>,
    configured: Option<ConfiguredServerPort>,
) -> PortChoice {
    match mimux_client::local_server::resolve_port(flag, environment, configured) {
        Ok(port) => PortChoice {
            port,
            environment_problem: None,
        },
        Err(error) => PortChoice {
            port: flag.or(configured).unwrap_or(ConfiguredServerPort::DEFAULT),
            environment_problem: Some(error.to_string()),
        },
    }
}

/// What the CLI's reader and, once the file parses, the server's readers refuse in the
/// configuration at `path`.
pub(super) fn configuration_check(
    path: &Path,
    cli_reading: Result<(), &UserConfigLoadError>,
    environment_problem: Option<&str>,
    server: Result<&ServerDoctorReport, &str>,
) -> Check {
    let mut problems = Vec::new();
    let mut fixes = Vec::new();
    let server_problems = server.map(|report| report.configuration_problems.as_slice());
    let server_problems = match cli_reading {
        // Each of the server's readers would repeat the parse failure in its own words.
        Err(error @ UserConfigLoadError::Unreadable(_)) => {
            problems.push(error.to_string());
            Ok(&[][..])
        }
        Err(error @ UserConfigLoadError::Setting(_)) => {
            problems.push(error.to_string());
            server_problems
        }
        Ok(()) => server_problems,
    };
    for problem in server_problems.unwrap_or_default() {
        if !problems.contains(problem) {
            problems.push(problem.clone());
        }
    }
    if !problems.is_empty() {
        fixes.push(format!(
            "Correct each setting above in `{}`, then restart Mimux with `mimux down` and `mimux up`, \
             since the server reads it as it starts.",
            path.display()
        ));
    }
    if let Some(problem) = environment_problem {
        problems.push(problem.to_owned());
        fixes.push("Set `MIMUX_PORT` to a port from 1 to 65535, or unset it.".to_owned());
    }
    if !problems.is_empty() {
        return Check::fail(CheckId::Configuration, problems.join("\n"), fixes.join(" "));
    }
    match server_problems {
        Err(reason) => Check::warn(
            CheckId::Configuration,
            format!(
                "`{}` parses, but mimux-server could not check its settings: {reason}",
                path.display()
            ),
            "Fix the Server executable check, then run `mimux doctor` again.",
        ),
        Ok(_) if !path.exists() => Check::pass(
            CheckId::Configuration,
            format!(
                "No configuration file at `{}` yet; `mimux setup` writes one.",
                path.display()
            ),
        ),
        Ok(_) => Check::pass(
            CheckId::Configuration,
            format!(
                "mimux-server accepts every setting in `{}`.",
                path.display()
            ),
        ),
    }
}

/// `remote.name`, without which mimux-server does not start. `lists_remote_hosts` and
/// `host_name` choose the fix, as setup would name the machine.
pub(super) fn machine_name_check(
    path: &Path,
    name: Result<Option<MachineName>, Error>,
    lists_remote_hosts: bool,
    host_name: Option<&str>,
) -> Check {
    match name {
        Ok(Some(name)) => Check::pass(
            CheckId::MachineName,
            format!("This machine is `{name}`, as `remote.name` names it."),
        ),
        Ok(None) => {
            let fix = match crate::machine_name::choose(None, None, lists_remote_hosts, host_name) {
                Ok(choice) => format!(
                    "Run `mimux setup`, which names this machine `{}` after its host name, or \
                     `mimux setup --name NAME` for another name.",
                    choice.name
                ),
                Err(crate::machine_name::MachineNameChoiceError::PeersNeedName) => {
                    "Run `mimux setup --name NAME` with the name the machines in `remote.hosts` \
                     reach this one by over SSH."
                        .to_owned()
                }
                Err(crate::machine_name::MachineNameChoiceError::NoUsableHostName) => {
                    "Run `mimux setup --name NAME`, such as `mimux setup --name desk`.".to_owned()
                }
            };
            Check::fail(
                CheckId::MachineName,
                format!(
                    "`remote.name` is missing from `{}`, and mimux-server does not start without \
                     it.",
                    path.display()
                ),
                fix,
            )
        }
        Err(error) => Check::fail(
            CheckId::MachineName,
            error.to_string(),
            format!(
                "Correct `remote.name` in `{}`, or replace it with `mimux setup --name NAME`.",
                path.display()
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use mimux_wire::server_doctor::HostedReleases;

    use super::*;
    use crate::doctor::report::CheckStatus;

    fn server_report(problems: &[&str]) -> ServerDoctorReport {
        ServerDoctorReport {
            hosted_releases: HostedReleases {
                pwf: "1.0.0".to_owned(),
                gtl: "1.0.0".to_owned(),
            },
            configuration_problems: problems.iter().map(|&problem| problem.to_owned()).collect(),
        }
    }

    /// A configuration file the CLI reads, which the server's report then judges.
    fn configuration() -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        std::fs::write(&path, "[remote]\nname = \"desk\"\n").unwrap();
        (directory, path)
    }

    #[test]
    fn an_unusable_environment_port_falls_back_to_the_flag_then_the_configured_port() {
        let configured = ConfiguredServerPort::try_new(7000).ok();
        let flag = ConfiguredServerPort::try_new(9000).ok();

        let chosen = choose_port(None, Some("0"), configured);
        assert_eq!(chosen.port, configured.unwrap());
        assert!(chosen.environment_problem.is_some());
        assert_eq!(choose_port(flag, Some("0"), configured).port, flag.unwrap());
        assert_eq!(
            choose_port(None, Some("0"), None).port,
            ConfiguredServerPort::DEFAULT
        );
        let usable = choose_port(None, Some("7100"), configured);
        assert_eq!(usable.port.get(), 7100);
        assert!(usable.environment_problem.is_none());
    }

    #[test]
    fn settings_the_server_refuses_fail_with_the_file_to_correct() {
        let (_directory, path) = configuration();
        let report = server_report(&["`apps` in `config.toml` has an unknown key"]);

        let check = configuration_check(&path, Ok(()), None, Ok(&report));

        assert_eq!(check.status(), CheckStatus::Fail);
        assert_eq!(check.detail(), "`apps` in `config.toml` has an unknown key");
        assert!(
            check
                .fix()
                .unwrap()
                .starts_with("Correct each setting above in")
        );
        let accepted = server_report(&[]);
        assert_eq!(
            configuration_check(&path, Ok(()), None, Ok(&accepted)).status(),
            CheckStatus::Pass
        );
    }

    #[test]
    fn a_file_the_cli_cannot_read_fails_without_the_servers_repeats_of_it() {
        let error = UserConfigLoadError::Unreadable(Error::InvalidInvocation(
            "`config.toml` is not valid TOML".to_owned(),
        ));
        let report = server_report(&["`config.toml` is not valid TOML: at line 1"]);

        let check = configuration_check(Path::new("config.toml"), Err(&error), None, Ok(&report));

        assert_eq!(check.status(), CheckStatus::Fail);
        assert_eq!(check.detail(), "`config.toml` is not valid TOML");
    }

    #[test]
    fn a_setting_the_cli_refuses_keeps_what_the_servers_readers_refuse() {
        let error = UserConfigLoadError::Setting(Error::InvalidInvocation(
            "`server.port` in `config.toml` is not a port".to_owned(),
        ));
        let report = server_report(&["`remote.hosts` in `config.toml` is not a list"]);

        let check = configuration_check(Path::new("config.toml"), Err(&error), None, Ok(&report));

        assert_eq!(check.status(), CheckStatus::Fail);
        assert_eq!(
            check.detail(),
            "`server.port` in `config.toml` is not a port\n\
             `remote.hosts` in `config.toml` is not a list"
        );
    }

    #[test]
    fn an_unusable_environment_port_fails_with_its_own_fix() {
        let (_directory, path) = configuration();

        let check = configuration_check(
            &path,
            Ok(()),
            Some("MIMUX_PORT is invalid"),
            Ok(&server_report(&[])),
        );

        assert_eq!(check.status(), CheckStatus::Fail);
        assert_eq!(
            check.fix(),
            Some("Set `MIMUX_PORT` to a port from 1 to 65535, or unset it.")
        );
    }

    #[test]
    fn a_configuration_the_server_could_not_check_warns() {
        let (_directory, path) = configuration();

        let check = configuration_check(
            &path,
            Ok(()),
            None,
            Err("`mimux-server` is not installed or executable"),
        );

        assert_eq!(check.status(), CheckStatus::Warn);
    }

    #[test]
    fn a_missing_name_fails_with_the_name_setup_would_give() {
        let name = |value: &str| MachineName::try_new(value.to_owned()).unwrap();
        let path = Path::new("config.toml");

        assert_eq!(
            machine_name_check(path, Ok(Some(name("desk"))), true, None).status(),
            CheckStatus::Pass
        );
        let guessed = machine_name_check(path, Ok(None), false, Some("Desk.example.com"));
        assert_eq!(guessed.status(), CheckStatus::Fail);
        assert!(
            guessed
                .fix()
                .unwrap()
                .starts_with("Run `mimux setup`, which names this machine `desk`"),
            "{guessed:?}"
        );
        let listed = machine_name_check(path, Ok(None), true, Some("desk"));
        assert!(
            listed.fix().unwrap().contains("`remote.hosts`"),
            "{listed:?}"
        );
        let unusable = machine_name_check(path, Ok(None), false, Some("--"));
        assert!(
            unusable.fix().unwrap().contains("--name desk"),
            "{unusable:?}"
        );
        let malformed = machine_name_check(
            path,
            Err(Error::InvalidInvocation(
                "`remote.name` is not a string".to_owned(),
            )),
            false,
            None,
        );
        assert_eq!(malformed.status(), CheckStatus::Fail);
        assert!(
            malformed
                .fix()
                .unwrap()
                .starts_with("Correct `remote.name`")
        );
    }
}
