//! `mimux-server doctor`, which `mimux doctor` runs: the releases of the modules this build
//! hosts, and what the server's own configuration readers refuse.

use std::path::Path;

use mimux_infra::{
    agent_turn_questions, apps, claude_usage, pushward::PushWardKeyFile, remote_hosts, web_push,
};
use mimux_wire::server_doctor::{HostedReleases, ServerDoctorReport};

use crate::config_file::ServerConfigPath;

pub(crate) fn run(home: &Path) -> anyhow::Result<()> {
    let config_path = ServerConfigPath::from_environment(false)?;
    let report = ServerDoctorReport {
        hosted_releases: HostedReleases {
            pwf: pwf_wire::RELEASE.to_owned(),
            gtl: gtl_server::RELEASE.to_owned(),
        },
        configuration_problems: configuration_problems(config_path.as_path(), home),
    };
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

/// What each reader the server runs at startup refuses in the configuration at `path`, once
/// each, with `~/` in `phone_card.key_file` standing for `home`. `mimux doctor` checks
/// `remote.name` itself, with a reader that accepts what the server's accepts.
fn configuration_problems(path: &Path, home: &Path) -> Vec<String> {
    let hosts = remote_hosts::read(path);
    let wake_targets = hosts
        .as_ref()
        .ok()
        .and_then(|config| problem(remote_hosts::read_wake_targets(path, &config.hosts)));
    let readings = [
        hosts.err().map(describe),
        wake_targets,
        problem(remote_hosts::read_wake_relay(path)),
        problem(remote_hosts::read_proxy(path)),
        problem(apps::read(path)),
        problem(web_push::config::read(path)),
        problem(claude_usage::accounts::read(path)),
        problem(agent_turn_questions::config::read(path)),
        problem(PushWardKeyFile::from_config(path, home)),
    ];
    let mut problems = Vec::new();
    for reading in readings.into_iter().flatten() {
        if !problems.contains(&reading) {
            problems.push(reading);
        }
    }
    problems
}

fn problem<T, E>(result: Result<T, E>) -> Option<String>
where
    E: std::error::Error + Send + Sync + 'static,
{
    result.err().map(describe)
}

fn describe(error: impl std::error::Error + Send + Sync + 'static) -> String {
    format!("{:#}", anyhow::Error::new(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems_in(contents: &str) -> Vec<String> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        std::fs::write(&path, contents).unwrap();
        configuration_problems(&path, directory.path())
    }

    #[test]
    fn example_config_works_with_and_without_optional_settings() {
        use mimux_local_transport::instance;
        use mimux_models::connections::ConfiguredServerPort;

        const EXAMPLE: &str = include_str!("../../../config/mimux/config.example.toml");
        let expanded = EXAMPLE.replace("\n# ", "\n");
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        for (contents, enabled) in [(EXAMPLE, false), (expanded.as_str(), true)] {
            std::fs::write(&path, contents).unwrap();
            let problems = configuration_problems(&path, directory.path());
            assert!(problems.is_empty(), "{problems:?}");
            let name = remote_hosts::read_name(&path).unwrap().unwrap();
            assert_eq!(name.as_ref(), "studio");
            let document = instance::read_configuration(&path).unwrap();
            let port = instance::configured_port(&document, &path).unwrap();
            assert_eq!(port.map(ConfiguredServerPort::get), enabled.then_some(8765));
            assert_eq!(remote_hosts::read_proxy(&path).unwrap().is_some(), enabled);
            assert_eq!(web_push::config::read(&path).unwrap().is_some(), enabled);
            let git = remote_hosts::read_git(&path).unwrap();
            assert_eq!(git.box_sync, enabled);
            assert_eq!(git.periodic_fetch, !enabled);
        }
    }

    #[test]
    fn a_configuration_the_readers_accept_or_a_missing_one_has_no_problems() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(
            configuration_problems(&directory.path().join("config.toml"), directory.path()),
            Vec::<String>::new()
        );
        assert_eq!(
            problems_in("[remote]\nname = \"desk\"\nhosts = [\"notebook\"]\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_proxy_needs_an_https_origin_and_a_specific_stream_address_when_supplied() {
        for settings in [
            "proxy_origin = 'http://localhost'",
            "proxy_origin = 'https://desk.example.test/app'",
            "proxy_stream_ip = '192.0.2.1'",
            "proxy_origin = 'https://desk.example.test'\nproxy_stream_ip = '0.0.0.0'",
            "proxy_origin = 'https://desk.example.test'\nproxy_stream_ip = 'desk'",
        ] {
            let problems = problems_in(&format!("[server]\n{settings}"));
            assert_eq!(problems.len(), 1, "{settings}: {problems:?}");
            assert!(problems[0].contains("proxy_"), "{problems:?}");
        }
    }

    #[test]
    fn each_refused_setting_is_a_problem_naming_it() {
        let problems = problems_in("[remote]\nhosts = [3]\n\n[push]\nvapid_contact = 3\n");

        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("`remote.hosts` in"), "{problems:?}");
        assert!(problems[1].starts_with("`push` in"), "{problems:?}");
    }

    #[test]
    fn a_file_that_is_not_toml_is_one_problem_however_many_readers_refuse_it() {
        let problems = problems_in("[remote\n");

        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("is not valid TOML"), "{problems:?}");
    }
}
