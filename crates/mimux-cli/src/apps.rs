use clap::{Args, Subcommand};
use mimux_client::request;
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::pb;
use serde::Serialize;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

const SCHEMA_VERSION: u8 = 1;

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List the configured local apps and whether each socket answers, starting none.
    List {
        /// Emit a versioned JSON report.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Serialize)]
struct AppsReport {
    schema_version: u8,
    apps: Vec<AppRecord>,
}

#[derive(Serialize)]
struct AppRecord {
    id: String,
    name: String,
    state: &'static str,
    start_command: Option<Vec<String>>,
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let Command::List { json } = arguments.command;
    let client = rpc::connect(port).await?;
    let apps = client
        .apps()
        .list_apps(request(pb::ListAppsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .apps
        .into_iter()
        .map(app_record)
        .collect::<Result<Vec<_>, _>>()?;
    if json {
        return Outcome::json(
            ExitCode::Success,
            &AppsReport {
                schema_version: SCHEMA_VERSION,
                apps,
            },
        );
    }
    if apps.is_empty() {
        return Ok(Outcome::success("No local apps are configured."));
    }
    Ok(Outcome::success(
        apps.iter()
            .map(|app| {
                format!(
                    "{} :: {} ({})",
                    app.id,
                    app.name,
                    app.state.replace('_', " ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

fn app_record(app: pb::LocalApp) -> Result<AppRecord, Error> {
    let state = match app.state() {
        pb::LocalAppState::Ready => "ready",
        pb::LocalAppState::Stopped => "stopped",
        pb::LocalAppState::Unreachable => "unreachable",
        pb::LocalAppState::Starting => "starting",
        pb::LocalAppState::StartFailed => "start_failed",
        pb::LocalAppState::Unspecified => {
            return Err(Error::Unexpected(format!(
                "the server reported app `{}` without a state",
                app.id
            )));
        }
    };
    Ok(AppRecord {
        id: app.id,
        name: app.name,
        state,
        start_command: (!app.start_command.is_empty()).then_some(app.start_command),
    })
}
