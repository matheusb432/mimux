//! `mimux agents quiet`: tells whether this machine's agents have rested for a number of minutes,
//! so an idle machine sleeps only once their work is over and stays awake whenever Mimux cannot
//! tell.

use std::time::Duration;

use clap::Args;
use mimux_client::request;
use mimux_models::{
    agents::{AgentStatuses, AgentTime, AgentsActivity},
    connections::ConfiguredServerPort,
};
use mimux_wire::{agents::follow_agents, pb};
use serde::Serialize;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

const SCHEMA_VERSION: u8 = 1;
const REST_MINUTES_MAX: u64 = 24 * 60;
/// Bounds connecting to the server and reading its first agents response.
const AGENTS_READ_DURATION_MAX: Duration = Duration::from_secs(15);

#[derive(Debug, Args)]
pub(super) struct QuietArguments {
    /// How many minutes, 1 to 1440, no agent of this machine may have been active.
    #[arg(long = "minutes", value_name = "MINUTES", value_parser = parse_rest)]
    rest: Duration,
}

fn parse_rest(value: &str) -> Result<Duration, String> {
    value
        .parse()
        .ok()
        .filter(|minutes| (1..=REST_MINUTES_MAX).contains(minutes))
        .map(Duration::from_mins)
        .ok_or_else(|| format!("the rest is 1 to {REST_MINUTES_MAX} minutes"))
}

pub(super) async fn quiet(
    port: ConfiguredServerPort,
    arguments: QuietArguments,
) -> Result<Outcome, Error> {
    let agents = tokio::time::timeout(AGENTS_READ_DURATION_MAX, read_local_agents(port))
        .await
        .map_err(|_| {
            Error::Unavailable("this machine's agents did not arrive in time".to_owned())
        })??;
    let activity = AgentsActivity::from_statuses(&agents);
    let quiet = activity.rested_for(arguments.rest, super::now());
    let code = if quiet {
        ExitCode::Success
    } else {
        ExitCode::Inactive
    };
    Outcome::json(code, &QuietReport::new(activity, quiet))
}

/// This machine's agents, from the agents stream's first response.
async fn read_local_agents(port: ConfiguredServerPort) -> Result<AgentStatuses, Error> {
    let client = rpc::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let connection = mimux_client::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{port}"),
    )
    .await
    .map_err(|error| unavailable(&error))?;
    let response = async {
        let mut stream = connection
            .open(pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
                local_only: true,
                ..pb::WatchAgentsRequest::default()
            }))
            .await
            .map_err(|error| unavailable(&error))?;
        stream
            .message::<pb::WatchAgentsResponse>()
            .await
            .map_err(|error| unavailable(&error))?
            .ok_or_else(|| Error::Unavailable("the server ended the agent stream".to_owned()))
    }
    .await;
    connection.close().await;
    let snapshot = follow_agents(None, response?)
        .map_err(|error| Error::Unexpected(format!("Mimux sent invalid agents: {error}")))?;
    Ok(snapshot.local)
}

fn unavailable(error: &mimux_client::streaming::StreamError) -> Error {
    Error::Unavailable(error.to_string())
}

#[derive(Serialize)]
struct QuietReport {
    schema_version: u8,
    /// Whether no agent has been active for the minutes asked.
    quiet: bool,
    agents_working: usize,
    /// The latest moment an agent was active, in RFC 3339; absent while one works or when the
    /// machine has no agent.
    last_active_at: Option<String>,
}

impl QuietReport {
    fn new(activity: AgentsActivity, quiet: bool) -> Self {
        let (agents_working, last_active_at) = match activity {
            AgentsActivity::Working(working) => (working.count().get(), None),
            AgentsActivity::Resting { last_active_at } => (0, last_active_at),
        };
        Self {
            schema_version: SCHEMA_VERSION,
            quiet,
            agents_working,
            last_active_at: last_active_at.map(timestamp_text),
        }
    }
}

fn timestamp_text(at: AgentTime) -> String {
    jiff::Timestamp::from_microsecond(at.unix_micros()).map_or_else(
        |_| at.unix_micros().to_string(),
        |timestamp| timestamp.to_string(),
    )
}
