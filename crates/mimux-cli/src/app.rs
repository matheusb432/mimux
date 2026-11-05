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
        Command::Agents(arguments) => {
            let configuration = UserConfig::load()?;
            crate::agents::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        Command::Apps(arguments) => {
            let configuration = UserConfig::load()?;
            crate::apps::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        #[cfg(target_os = "linux")]
        Command::Ghostty(arguments) => {
            let configuration = UserConfig::load()?;
            let port = configured_port(cli.port, &configuration)?;
            crate::ghostty::run(port, arguments, &configuration).await
        }
        Command::Terminal(arguments) => {
            let configuration = UserConfig::load()?;
            crate::terminal::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        Command::Connect(arguments) => {
            let mut configuration = UserConfig::load()?;
            let port = configured_port(cli.port, &configuration)?;
            crate::connections::open(port, &mut configuration, arguments.no_open).await
        }
        Command::Lan(arguments) => {
            let configuration = UserConfig::load()?;
            crate::connections::lan(
                configured_port(cli.port, &configuration)?,
                arguments.command,
            )
        }
        Command::Pair(arguments) => {
            let configuration = UserConfig::load()?;
            crate::connections::pair(configured_port(cli.port, &configuration)?, arguments)
        }
        Command::Devices(arguments) => {
            let configuration = UserConfig::load()?;
            crate::connections::devices(
                configured_port(cli.port, &configuration)?,
                arguments.command,
            )
            .await
        }
        Command::Project(arguments) => {
            let configuration = UserConfig::load()?;
            crate::project::run(
                configured_port(cli.port, &configuration)?,
                arguments.command,
            )
            .await
        }
        Command::Profile(arguments) => {
            let configuration = UserConfig::load()?;
            crate::profile::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        Command::Settings(arguments) => {
            let configuration = UserConfig::load()?;
            crate::settings::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        Command::Push(arguments) => {
            let configuration = UserConfig::load()?;
            crate::push::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        Command::File(arguments) => {
            let configuration = UserConfig::load()?;
            crate::file::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        Command::Forward(arguments) => {
            let configuration = UserConfig::load()?;
            crate::forward::run(configured_port(cli.port, &configuration)?, arguments).await
        }
        Command::Data(arguments) => crate::data::dispatch(arguments.command),
        Command::Setup => {
            let mut configuration = UserConfig::load()?;
            let port = configured_port(cli.port, &configuration)?;
            crate::lifecycle::setup(port, &mut configuration).await
        }
        Command::Up => crate::lifecycle::up(),
        Command::Down => crate::lifecycle::down(),
        Command::Status(args) => {
            let configuration = UserConfig::load()?;
            crate::server::status(configured_port(cli.port, &configuration)?, args.json)
        }
        Command::Autostart(args) => {
            let configuration = UserConfig::load()?;
            let port = configured_port(cli.port, &configuration)?;
            match args.command {
                AutostartCommand::Enable => crate::lifecycle::set_autostart(port, true).await,
                AutostartCommand::Disable => crate::lifecycle::set_autostart(port, false).await,
            }
        }
        Command::Tailscale(args) => tailscale(cli.port, args.command),
    }
}

fn tailscale(
    port: Option<ConfiguredServerPort>,
    command: TailscaleCommand,
) -> Result<Outcome, Error> {
    let configuration = UserConfig::load()?;
    let port = configured_port(port, &configuration)?;
    let runner = CommandRunner::new(TAILSCALE_CLI_DURATION_MAX);
    match command {
        TailscaleCommand::Enable(args) => crate::tailscale::enable(port, args.json, &runner),
        TailscaleCommand::Status(args) => crate::tailscale::status(port, args.json, &runner),
        TailscaleCommand::Disable(args) => crate::tailscale::disable(port, args.json, &runner),
    }
}

fn configured_port(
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
