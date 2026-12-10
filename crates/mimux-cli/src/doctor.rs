//! `mimux doctor`: checks each step of setting Mimux up on this machine that commonly fails,
//! says how to fix each failure, and runs after `mimux connect` fails to start Mimux.

mod agents;
mod configuration;
mod firewall;
mod releases;
mod report;
mod service;
mod streams;

use clap::Args;
use mimux_models::connections::{ConfiguredServerPort, TAILSCALE_CLI_DURATION_MAX};

use self::report::{Check, DoctorReport};
use crate::{config::UserConfig, error::Error, output::Outcome, process::CommandRunner};

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    /// Print the versioned JSON report.
    #[arg(long)]
    json: bool,
}

pub(crate) async fn run(
    port: Option<ConfiguredServerPort>,
    arguments: &Arguments,
) -> Result<Outcome, Error> {
    let report = inspect(port).await;
    if arguments.json {
        Outcome::json(report.exit_code(), &report)
    } else {
        Ok(Outcome::stdout(report.exit_code(), report.text()))
    }
}

/// Adds what the checks find to `failure`, which reports why `connect` could not start Mimux, on
/// stderr, keeping `failure`'s exit code; `port` is the port `connect` chose or was given.
pub(crate) async fn after_failed_start(
    port: Option<ConfiguredServerPort>,
    mut failure: Outcome,
) -> Outcome {
    let report = inspect(port).await;
    if !failure.stderr.is_empty() && !failure.stderr.ends_with('\n') {
        failure.stderr.push('\n');
    }
    if !failure.stdout.is_empty() || !failure.stderr.is_empty() {
        failure.stderr.push('\n');
    }
    failure.stderr.push_str("`mimux doctor` found:\n");
    failure.stderr.push_str(&report.text());
    failure
}

async fn inspect(port_flag: Option<ConfiguredServerPort>) -> DoctorReport {
    let configuration = UserConfig::resolved_path().map(|path| {
        let loaded = UserConfig::load_from(path.clone());
        (path, loaded)
    });
    let port_choice = configuration::choose_port(
        port_flag,
        std::env::var("MIMUX_PORT").ok().as_deref(),
        configuration
            .as_ref()
            .ok()
            .and_then(|(_, loaded)| loaded.as_ref().ok())
            .and_then(UserConfig::server_port),
    );
    let port = port_choice.port;
    let server = crate::lifecycle::server_executable();
    let server_report = match &server {
        Ok(path) => releases::server_report(path),
        Err(error) => Err(error.to_string()),
    };

    let mut checks = vec![service::server_executable_check(
        server.as_ref().map(std::path::PathBuf::as_path),
    )];
    match &configuration {
        Ok((path, loaded)) => {
            checks.push(configuration::configuration_check(
                path,
                loaded.as_ref().map(|_| ()),
                port_choice.environment_problem.as_deref(),
                server_report.as_ref().map_err(String::as_str),
            ));
            checks.push(match loaded {
                Ok(configuration) => configuration::machine_name_check(
                    path,
                    configuration.machine_name(),
                    configuration.lists_remote_hosts(),
                    gethostname::gethostname().to_str(),
                ),
                Err(_) => Check::skip(
                    report::CheckId::MachineName,
                    "Waits on the Configuration check, whose problems keep mimux from reading \
                     the file's settings.",
                ),
            });
        }
        Err(error) => {
            checks.push(Check::fail(
                report::CheckId::Configuration,
                error.to_string(),
                "Set `MIMUX_CONFIG` to the configuration file's path.",
            ));
            checks.push(Check::skip(
                report::CheckId::MachineName,
                "Waits on the Configuration check, since no configuration file is known.",
            ));
        }
    }
    checks.push(service::multiplexer_check(crate::config::database_path()).await);
    checks.push(service::service_check(
        mimux_native_service::MimuxService::status(),
    ));
    let server_state = crate::server::current_state(port);
    checks.push(service::server_check(server_state.as_ref()));
    let tailscale =
        crate::tailscale::inspect_status(port, &CommandRunner::new(TAILSCALE_CLI_DURATION_MAX));
    checks.push(streams::webtransport_check(
        port,
        server_state.as_ref(),
        crate::server::udp_sockets(port).as_deref(),
        tailscale.as_ref(),
    ));
    checks.push(firewall::check(port, server.as_deref().ok()));
    checks.push(streams::tailscale_check(tailscale.as_ref()));
    checks.extend(agents::checks(crate::agents::install::registrations()));
    let hosted = server_report
        .as_ref()
        .map(|report| &report.hosted_releases)
        .map_err(String::as_str);
    let [pwf, gtl] = releases::reported_releases([&releases::PWF, &releases::GTL]);
    checks.push(releases::release_check(
        &releases::PWF,
        hosted.map(|releases| releases.pwf.as_str()),
        pwf,
    ));
    checks.push(releases::release_check(
        &releases::GTL,
        hosted.map(|releases| releases.gtl.as_str()),
        gtl,
    ));
    DoctorReport::new(checks)
}
