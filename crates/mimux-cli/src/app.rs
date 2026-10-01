use mimux_models::connections::TAILSCALE_CLI_DURATION_MAX;

use crate::{
    cli::{AutostartCommand, Cli, Command, TailscaleCommand},
    config::UserConfig,
    error::Error,
    output::Outcome,
    process::CommandRunner,
};

const DEFAULT_PORT: u16 = 7681;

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
        }
        Command::Project(arguments) => {
            let configuration = UserConfig::load()?;
            crate::project::run(
                configured_port(cli.port, &configuration)?,
                arguments.command,
            )
            .await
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
        Command::Tailscale(args) => {
            let configuration = UserConfig::load()?;
            let port = configured_port(cli.port, &configuration)?;
            let runner = CommandRunner::new(TAILSCALE_CLI_DURATION_MAX);
            match args.command {
                TailscaleCommand::Enable(args) => {
                    crate::tailscale::enable(port, args.json, &runner)
                }
                TailscaleCommand::Status(args) => {
                    crate::tailscale::status(port, args.json, &runner)
                }
                TailscaleCommand::Disable(args) => {
                    crate::tailscale::disable(port, args.json, &runner)
                }
            }
        }
    }
}

fn configured_port(flag: Option<u16>, configuration: &UserConfig) -> Result<u16, Error> {
    resolve_port(
        flag,
        std::env::var("MIMUX_PORT").ok().as_deref(),
        configuration.server_port(),
    )
}

fn resolve_port(
    flag: Option<u16>,
    environment: Option<&str>,
    configuration: Option<u16>,
) -> Result<u16, Error> {
    if let Some(port) = flag {
        return Ok(port);
    }
    let Some(value) = environment else {
        return Ok(configuration.unwrap_or(DEFAULT_PORT));
    };
    let port = value.trim().parse::<u16>().map_err(|_| {
        Error::InvalidInvocation("MIMUX_PORT must be an integer from 1 through 65535".to_owned())
    })?;
    if port == 0 {
        return Err(Error::InvalidInvocation(
            "MIMUX_PORT must be an integer from 1 through 65535".to_owned(),
        ));
    }
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_precedence_is_flag_then_environment_then_configuration_then_default() {
        assert_eq!(
            resolve_port(Some(9000), Some("8000"), Some(7000)).unwrap(),
            9000
        );
        assert_eq!(resolve_port(None, Some("8000"), Some(7000)).unwrap(), 8000);
        assert_eq!(resolve_port(None, None, Some(7000)).unwrap(), 7000);
        assert_eq!(resolve_port(None, None, None).unwrap(), 7681);
    }

    #[test]
    fn invalid_environment_port_is_an_invocation_error() {
        let error = resolve_port(None, Some("nope"), Some(7000)).unwrap_err();
        assert!(matches!(error, Error::InvalidInvocation(_)));
    }
}
