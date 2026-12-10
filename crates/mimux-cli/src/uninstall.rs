//! `mimux uninstall`: undoes what Mimux registers outside its own folders on this machine, the
//! user service, Tailscale Serve's root handler, and the agent hooks and MCP servers, and with
//! `--purge` deletes those folders.

mod purge;

use clap::Args;
use mimux_models::connections::{
    ConfiguredServerPort, TAILSCALE_CLI_DURATION_MAX, TailscaleUnavailable,
    TailscaleUnavailableReason,
};
use mimux_native_service::{MimuxService, ServiceStatus};

use crate::{
    agents::install::Homes,
    config::UserConfig,
    error::Error,
    lifecycle::native_service_error,
    output::{ExitCode, Outcome},
    process::CommandRunner,
    tailscale::{RootMappingError, RootOwner, RootRemoval},
};

#[derive(Debug, Args)]
pub struct Arguments {
    /// Also delete Mimux's configuration, data, logs, and caches, once confirmed on the terminal.
    #[arg(long)]
    purge: bool,
    /// Confirm `--purge` without asking, as it needs when not run from a terminal.
    #[arg(long, requires = "purge")]
    yes: bool,
    /// Print what would change without changing anything.
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    homes: Homes,
}

pub(crate) fn run(
    port: Option<ConfiguredServerPort>,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let port = server_port(port);
    let purge = if arguments.purge {
        Some(purge::Plan::current()?)
    } else {
        None
    };
    if arguments.dry_run {
        return Ok(preview(&port, arguments.homes, purge.as_ref()));
    }
    let purge = purge
        .map(|plan| plan.confirm(arguments.yes, port.as_ref().copied()))
        .transpose()?;
    let mut report = Report::default();
    if let Err(error) = remove_service(&mut report) {
        report.failed(
            native_service_error(&error).exit_code(),
            service_kept(&error, &port, Run::Real),
        );
        return Ok(report.into_outcome());
    }
    remove_serve_mapping(&port, &mut report);
    match crate::agents::install::uninstall(arguments.homes, false) {
        Ok(lines) => lines.lines().for_each(|line| report.done(line)),
        Err(error) => report.failed(
            error.exit_code(),
            format!("the agent hooks and MCP servers stay: {error}"),
        ),
    }
    match purge {
        Some(plan) => plan.delete(&mut report),
        None => report.done(
            "Kept Mimux's configuration, data, logs, and caches; `mimux uninstall --purge` deletes \
             them.",
        ),
    }
    report.done(programs_left());
    Ok(report.into_outcome())
}

/// Reports what [`run`] would change, reading the service, Serve, the agent homes, and the folders
/// without changing any, and reports a step that would fail, and where the run would stop, as
/// [`run`] would.
fn preview(
    port: &Result<ConfiguredServerPort, Error>,
    homes: Homes,
    purge: Option<&purge::Plan>,
) -> Outcome {
    let mut report = Report::default();
    let registration = MimuxService::REGISTRATION;
    match service_status(&mut report) {
        Ok(None) => {}
        Ok(Some(ServiceStatus::NotInstalled)) => {
            report.done(format!("The {registration} is not registered."));
        }
        Ok(Some(ServiceStatus::Running)) => {
            report.done(format!("Would stop Mimux and remove the {registration}."));
        }
        Ok(Some(ServiceStatus::Stopped)) => {
            report.done(format!("Would remove the {registration}."));
        }
        Err(error) => {
            report.failed(
                native_service_error(&error).exit_code(),
                service_kept(&error, port, Run::Dry),
            );
            return report.into_outcome();
        }
    }
    if let Some(port) = known_port(port, &mut report) {
        let runner = CommandRunner::new(TAILSCALE_CLI_DURATION_MAX);
        match crate::tailscale::inspect_root_mapping(port, &runner) {
            Ok(RootOwner::Mimux { url }) => report.done(format!(
                "Would remove Tailscale Serve's mapping of {url} to Mimux; its other handlers \
                 would stay."
            )),
            Ok(RootOwner::Absent) => report.done("Tailscale Serve maps nothing to Mimux."),
            Ok(RootOwner::Foreign { target }) => report.done(format!(
                "Tailscale Serve's root handler serves `{target}`, not Mimux, so it would stay."
            )),
            Err(error) => report_serve_mapping_error(error, port, Run::Dry, &mut report),
        }
    }
    match crate::agents::install::uninstall(homes, true) {
        Ok(lines) => lines.lines().for_each(|line| report.done(line)),
        Err(error) => report.failed(error.exit_code(), error.to_string()),
    }
    match purge {
        Some(plan) => plan.preview(port.as_ref().copied(), &mut report),
        None => report.done(
            "Would keep Mimux's configuration, data, logs, and caches; `--purge` deletes them.",
        ),
    }
    report.into_outcome()
}

/// The port Mimux's Tailscale mapping targets: the flag's, else `MIMUX_PORT`, else the
/// configuration's, which is read only when neither names one, so a broken configuration keeps the
/// other steps running.
fn server_port(flag: Option<ConfiguredServerPort>) -> Result<ConfiguredServerPort, Error> {
    let environment = std::env::var("MIMUX_PORT").ok();
    let configured = if flag.is_none() && environment.is_none() {
        UserConfig::load()?.server_port()
    } else {
        None
    };
    Ok(mimux_client::local_server::resolve_port(
        flag,
        environment.as_deref(),
        configured,
    )?)
}

/// Stops and unregisters the service; the caller changes nothing more when this fails, since the
/// server could otherwise go on running from a registration that remains.
fn remove_service(report: &mut Report) -> Result<(), mimux_native_service::Error> {
    let registration = MimuxService::REGISTRATION;
    match service_status(report)? {
        None => return Ok(()),
        Some(ServiceStatus::NotInstalled) => {
            report.done(format!("The {registration} is not registered."));
            return Ok(());
        }
        Some(ServiceStatus::Running) => {
            MimuxService::stop()?;
            report.done("Stopped Mimux.");
        }
        Some(ServiceStatus::Stopped) => {}
    }
    MimuxService::unregister()?;
    report.done(format!("Removed the {registration}."));
    Ok(())
}

/// The service's status, or `None` once the report warns that this machine has no service manager
/// that could have registered it.
fn service_status(
    report: &mut Report,
) -> Result<Option<ServiceStatus>, mimux_native_service::Error> {
    match MimuxService::status() {
        Ok(status) => Ok(Some(status)),
        Err(error @ mimux_native_service::Error::NoServiceManager { .. }) => {
            report.warned(format!(
                "{error}, so no Mimux service is registered. If systemd's `systemctl` is installed \
                 outside PATH, run `mimux uninstall` again with it on PATH to remove the service."
            ));
            Ok(None)
        }
        Err(error @ mimux_native_service::Error::UnsupportedPlatform) => {
            report.warned(format!("{error}, so no Mimux service is registered."));
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Why the service step stops uninstalling, and the commands that remove the Serve mapping and the
/// agent hooks on their own meanwhile.
fn service_kept(
    error: &mimux_native_service::Error,
    port: &Result<ConfiguredServerPort, Error>,
    run: Run,
) -> String {
    let stopped = match run {
        Run::Real => "nothing else was changed",
        Run::Dry => "uninstalling would stop there and change nothing else",
    };
    let disable = match port {
        Ok(port) => format!("`mimux --port {port} tailscale disable`"),
        Err(_) => "`mimux --port <Mimux's port> tailscale disable`".to_owned(),
    };
    let again = match error {
        mimux_native_service::Error::UserManagerUnreachable { .. } => {
            " Run `mimux uninstall` again in a login session of this user, where systemd's user \
             manager answers, to remove the rest."
        }
        _ => "",
    };
    format!(
        "{}; {stopped}. `mimux agents uninstall` and {disable} remove the agent hooks and \
         Tailscale Serve's mapping on their own.{again}",
        error.to_string().trim_end()
    )
}

fn remove_serve_mapping(port: &Result<ConfiguredServerPort, Error>, report: &mut Report) {
    let Some(port) = known_port(port, report) else {
        return;
    };
    let runner = CommandRunner::new(TAILSCALE_CLI_DURATION_MAX);
    match crate::tailscale::remove_root_mapping(port, &runner) {
        Ok(RootRemoval::Removed { url }) => report.done(format!(
            "Removed Tailscale Serve's mapping of {url} to Mimux; its other handlers stay."
        )),
        Ok(RootRemoval::Absent) => report.done("Tailscale Serve maps nothing to Mimux."),
        Ok(RootRemoval::Foreign { target }) => report.done(format!(
            "Tailscale Serve's root handler serves `{target}`, not Mimux, so it stays."
        )),
        Err(error) => report_serve_mapping_error(error, port, Run::Real, report),
    }
}

/// Mimux's port, or `None` once the report says the Serve mapping goes unchecked without it.
fn known_port(
    port: &Result<ConfiguredServerPort, Error>,
    report: &mut Report,
) -> Option<ConfiguredServerPort> {
    match port {
        Ok(port) => Some(*port),
        Err(error) => {
            report.failed(
                error.exit_code(),
                format!(
                    "Tailscale Serve may still map to Mimux, since its port is unknown: {}. Pass \
                     `--port` to remove that mapping",
                    error.to_string().trim_end()
                ),
            );
            None
        }
    }
}

/// Whether a step changes what it reports, or only says what it would change.
#[derive(Clone, Copy)]
enum Run {
    Real,
    Dry,
}

fn report_serve_mapping_error(
    error: RootMappingError,
    port: ConfiguredServerPort,
    run: Run,
    report: &mut Report,
) {
    let disable = format!("`mimux --port {port} tailscale disable`");
    let kept = |url: &str| match run {
        Run::Real => format!("Tailscale Serve still maps {url} to Mimux"),
        Run::Dry => format!("Tailscale Serve's mapping of {url} to Mimux would stay"),
    };
    match error {
        RootMappingError::Unread(Error::TailscaleUnavailable(TailscaleUnavailable {
            reason: TailscaleUnavailableReason::NotInstalled,
            ..
        })) => report.warned(format!(
            "found no `tailscale` command, so Tailscale Serve went unchecked; if Tailscale is \
             installed outside PATH, Serve may still map to Mimux, which {disable} removes when \
             run with `tailscale` on PATH"
        )),
        RootMappingError::Unread(error) => report.failed(
            error.exit_code(),
            format!(
                "Tailscale Serve may still map to Mimux, since reading its configuration failed: \
                 {}. Once that is resolved, {disable} removes such a mapping",
                error.to_string().trim_end()
            ),
        ),
        RootMappingError::Kept { url, error } => report.failed(
            error.exit_code(),
            format!(
                "{}: {}. Once that is resolved, {disable} removes it",
                kept(&url),
                error.to_string().trim_end()
            ),
        ),
        RootMappingError::UnderOtherName { url, error } => report.failed(
            error.exit_code(),
            format!("{}: {}", kept(&url), error.to_string().trim_end()),
        ),
    }
}

/// Where the programs stay, which removing is up to what installed them.
fn programs_left() -> String {
    match (
        std::env::current_exe(),
        crate::lifecycle::server_beside_this_executable(),
    ) {
        (Ok(cli), Ok(server)) => format!(
            "Mimux's programs stay: delete {} and {} to remove them.",
            cli.display(),
            server.display()
        ),
        _ => {
            "Mimux's programs, mimux and mimux-server, stay: delete them to remove them.".to_owned()
        }
    }
}

/// What each step did, what it could not check, and the steps that failed, which exit with the
/// first failure's code.
#[derive(Default)]
struct Report {
    done: Vec<String>,
    warnings: Vec<String>,
    failures: Vec<(ExitCode, String)>,
}

impl Report {
    fn done(&mut self, line: impl Into<String>) {
        self.done.push(line.into());
    }

    fn warned(&mut self, message: String) {
        self.warnings.push(message);
    }

    fn failed(&mut self, code: ExitCode, message: String) {
        self.failures.push((code, message));
    }

    fn into_outcome(self) -> Outcome {
        let code = self
            .failures
            .first()
            .map_or(ExitCode::Success, |&(code, _)| code);
        let mut stdout = String::new();
        for line in &self.done {
            stdout.push_str(line);
            stdout.push('\n');
        }
        let mut stderr = String::new();
        for message in &self.warnings {
            stderr.push_str("mimux: warning: ");
            stderr.push_str(message);
            stderr.push('\n');
        }
        for (_, message) in &self.failures {
            stderr.push_str("mimux: ");
            stderr.push_str(message);
            stderr.push('\n');
        }
        Outcome {
            code,
            stdout,
            stderr,
        }
    }
}
