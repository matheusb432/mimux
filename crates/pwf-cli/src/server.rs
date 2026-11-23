//! Reports the tasks module that mimux-server hosts; mimux starts and stops it.

use std::time::Duration;

use anyhow::{Context as _, ensure};
use clap::{Args, Subcommand};
use pwf_client::PwfClient;

use crate::{
    command::{
        DOCTOR_COMMAND, SERVER_INSTALL_COMMAND, SERVER_RESTART_COMMAND, SERVER_START_COMMAND,
        SERVER_STATUS_COMMAND,
    },
    console::Console,
};

const HEALTH_TIMEOUT: Duration = Duration::from_secs(6);
/// How the user starts the tasks module, with the rest of mimux-server.
pub(crate) const MIMUX_UP_COMMAND: &str = "mimux up";
/// How the user stops the tasks module, with the rest of mimux-server.
pub(crate) const MIMUX_DOWN_COMMAND: &str = "mimux down";

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Point at `mimux up`, which starts mimux-server and its tasks module.
    #[command(name = SERVER_INSTALL_COMMAND.name())]
    Install,
    /// Point at `mimux down`, which stops mimux-server and its tasks module.
    Uninstall,
    /// Point at `mimux up`, which starts mimux-server and its tasks module.
    #[command(name = SERVER_START_COMMAND.name())]
    Start,
    /// Point at `mimux down`, which stops mimux-server and its tasks module.
    Stop,
    /// Point at `mimux up`, which restarts mimux-server and its tasks module.
    #[command(name = SERVER_RESTART_COMMAND.name())]
    Restart,
    /// Show whether the tasks module answers on mimux-server's local socket, and its release.
    #[command(name = SERVER_STATUS_COMMAND.name())]
    Status,
}

pub async fn run(arguments: Arguments, _console: Console) -> anyhow::Result<String> {
    match arguments.command {
        Command::Install | Command::Start | Command::Restart => Ok(format!(
            "mimux-server hosts pwf's server as its tasks module; run `{MIMUX_UP_COMMAND}` to start it"
        )),
        Command::Uninstall | Command::Stop => Ok(format!(
            "mimux-server hosts pwf's server as its tasks module; run `{MIMUX_DOWN_COMMAND}` to stop it"
        )),
        Command::Status => status().await,
    }
}

async fn status() -> anyhow::Result<String> {
    let endpoint = pwf_client::local_endpoint_path()?;
    let health = tokio::time::timeout(HEALTH_TIMEOUT, async {
        let client = PwfClient::connect_local().await?;
        Ok::<_, anyhow::Error>(client.health().await?)
    })
    .await
    .with_context(|| {
        format!(
            "the tasks module did not answer within {} seconds; run `{DOCTOR_COMMAND}`",
            HEALTH_TIMEOUT.as_secs()
        )
    })?
    .with_context(|| {
        format!(
            "the tasks module does not answer on {}; run `{MIMUX_UP_COMMAND}`",
            endpoint.display()
        )
    })?;
    ensure!(
        health.serving,
        "the tasks module on {} is not serving; run `{DOCTOR_COMMAND}`",
        endpoint.display()
    );
    Ok(format!(
        "tasks module serving on {}\nserver version: {}\nclient version: {}",
        endpoint.display(),
        health.version.as_deref().unwrap_or("unknown"),
        env!("CARGO_PKG_VERSION"),
    ))
}
