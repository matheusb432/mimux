use mimux_models::connections::{ConfiguredServerPort, TAILSCALE_CLI_DURATION_MAX};

use crate::{
    cli::{AutostartCommand, Cli, Command, TailscaleCommand},
    config::UserConfig,
    error::Error,
    output::Outcome,
    process::CommandRunner,
};

pub fn run(cli: Cli) -> Outcome {
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Error::Unexpected(format!("starting the CLI runtime failed: {error}")))
        .and_then(|runtime| runtime.block_on(run_inner(cli)));
    match result {
        Ok(outcome) => outcome,
        Err(error) => Outcome::from_error(&error),
    }
}

async fn run_inner(cli: Cli) -> Result<Outcome, Error> {
    match cli.command {
        Command::Agents(arguments) => crate::agents::run(resolved_port(cli.port)?, arguments).await,
        Command::Apps(arguments) => crate::apps::run(resolved_port(cli.port)?, arguments).await,
        Command::Wake(arguments) => crate::wake::run(cli.port, arguments).await,
        Command::Workspace(arguments) => {
            crate::workspace::run(resolved_port(cli.port)?, arguments).await
        }
        // A hook that must not fail its prompt reads no configuration.
        Command::Ask(arguments) => Ok(crate::ask::run(&arguments)),
        #[cfg(target_os = "linux")]
        Command::Gui(arguments) => {
            let configuration = UserConfig::load()?;
            let port = configured_port(cli.port, &configuration)?;
            crate::gui::run(port, arguments, &configuration).await
        }
        Command::Terminal(arguments) => {
            crate::terminal::run(resolved_port(cli.port)?, arguments).await
        }
        Command::Monitor(arguments) => {
            crate::monitor::run(resolved_port(cli.port)?, arguments).await
        }
        Command::Connect(arguments) => {
            crate::connections::connect(cli.port, arguments.no_open, arguments.name).await
        }
        Command::Demo => crate::demo::run(cli.port),
        // Both read a passcode from stdin, when given one, before the configuration.
        Command::Pair(arguments) => crate::connections::pair(cli.port, arguments).await,
        Command::Devices(arguments) => {
            crate::connections::devices(cli.port, arguments.command).await
        }
        Command::Project(arguments) => {
            crate::project::run(resolved_port(cli.port)?, arguments.command).await
        }
        Command::Profile(arguments) => {
            crate::profile::run(resolved_port(cli.port)?, arguments).await
        }
        Command::Settings(arguments) => {
            crate::settings::run(resolved_port(cli.port)?, arguments).await
        }
        Command::Push(arguments) => crate::push::run(resolved_port(cli.port)?, arguments).await,
        Command::PhoneCard(arguments) => {
            crate::phone_card::run(resolved_port(cli.port)?, arguments).await
        }
        Command::File(arguments) => crate::file::run(resolved_port(cli.port)?, arguments).await,
        // The server answers the tool list without configuration and resolves the port on each
        // call until one connects, so a broken configuration fails calls rather than the start.
        Command::Mcp => mimux_mcp::run(cli.port)
            .await
            .map(|()| Outcome::silent())
            .map_err(|error| Error::Unexpected(error.to_string())),
        Command::Forward(arguments) => {
            crate::forward::run(resolved_port(cli.port)?, arguments).await
        }
        Command::Data(arguments) => crate::data::dispatch(cli.port, arguments.command),
        // Bindings and link opening read no port, so they work while the server is down.
        #[cfg(unix)]
        Command::Tmux(arguments) => crate::tmux::run(arguments).await,
        Command::Setup(arguments) => {
            let mut configuration = UserConfig::load()?;
            let port = configured_port(cli.port, &configuration)?;
            crate::lifecycle::setup(
                port,
                &mut configuration,
                arguments.name,
                arguments.non_interactive,
            )
            .await
        }
        #[cfg(any(target_os = "linux", windows))]
        Command::Update(arguments) => crate::update::run(cli.port, &arguments),
        Command::Up => crate::lifecycle::up_with_next_step().await,
        Command::Down => crate::lifecycle::down(),
        Command::Status(args) => {
            crate::server::status_with_sleep_holds(resolved_port(cli.port)?, args.json).await
        }
        // Reads a broken configuration as one of its findings rather than failing on it.
        Command::Doctor(arguments) => crate::doctor::run(cli.port, &arguments).await,
        Command::Autostart(args) => {
            let port = resolved_port(cli.port)?;
            match args.command {
                AutostartCommand::Enable => crate::lifecycle::set_autostart(port, true).await,
                AutostartCommand::Disable => crate::lifecycle::set_autostart(port, false).await,
            }
        }
        Command::Tailscale(args) => tailscale(cli.port, args.command),
        // Reads the configuration only for the port, so a broken one keeps the other steps.
        Command::Uninstall(arguments) => crate::uninstall::run(cli.port, arguments),
    }
}

fn tailscale(
    port: Option<ConfiguredServerPort>,
    command: TailscaleCommand,
) -> Result<Outcome, Error> {
    let port = resolved_port(port)?;
    let runner = CommandRunner::new(TAILSCALE_CLI_DURATION_MAX);
    match command {
        TailscaleCommand::Enable(args) => crate::tailscale::enable(port, args.json, &runner),
        TailscaleCommand::Status(args) => crate::tailscale::status(port, args.json, &runner),
        TailscaleCommand::Disable(args) => crate::tailscale::disable(port, args.json, &runner),
    }
}

pub(crate) fn resolved_port(
    flag: Option<ConfiguredServerPort>,
) -> Result<ConfiguredServerPort, Error> {
    configured_port(flag, &UserConfig::load()?)
}

pub(crate) fn configured_port(
    flag: Option<ConfiguredServerPort>,
    configuration: &UserConfig,
) -> Result<ConfiguredServerPort, Error> {
    Ok(mimux_client::local_server::resolve_port(
        flag,
        std::env::var("MIMUX_PORT").ok().as_deref(),
        configuration.server_port(),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_environment_port_is_an_invocation_error() {
        let error = mimux_client::local_server::resolve_port(None, Some("0"), None).unwrap_err();
        assert!(matches!(Error::from(error), Error::InvalidInvocation(_)));
    }
}
