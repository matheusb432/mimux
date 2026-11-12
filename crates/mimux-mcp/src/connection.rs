//! The connection to this machine's mimux-server, opened by the first call that needs it; a
//! failed attempt leaves the next call to try again.

use std::time::Duration;

use mimux_client::{
    MimuxClient, local_server, request,
    streaming::{ClientStream, StreamConnection, StreamError},
};
use mimux_models::{
    agents::{AgentsSnapshot, RemoteHostAgentsObservation},
    connections::ConfiguredServerPort,
};
use mimux_wire::pb;
use tokio::{sync::Mutex, time::Instant};

use crate::ToolError;

/// Bounds the wait for a feed's first message.
const FEED_FIRST_MESSAGE_WAIT_MAX: Duration = Duration::from_secs(15);
/// Bounds the wait for configured hosts' agents, which the server observes only while a client
/// follows them, so a first snapshot can list them as pending.
const HOST_AGENTS_WAIT_MAX: Duration = Duration::from_secs(5);
const AGENTS_FEED: &str = "agents";

pub(crate) struct Server {
    port_flag: Option<ConfiguredServerPort>,
    connection: Mutex<Option<Connection>>,
}

#[derive(Clone)]
pub(crate) struct Connection {
    pub(crate) port: ConfiguredServerPort,
    pub(crate) client: MimuxClient,
}

impl Server {
    pub(crate) fn new(port_flag: Option<ConfiguredServerPort>) -> Self {
        Self {
            port_flag,
            connection: Mutex::default(),
        }
    }

    /// Applies the CLI's port precedence: the `--port` flag, `MIMUX_PORT`, the configuration,
    /// then the default. The configuration is read again on each call until one connects.
    pub(crate) fn port(&self) -> Result<ConfiguredServerPort, ToolError> {
        if let Some(port) = self.port_flag {
            return Ok(port);
        }
        let environment = std::env::var("MIMUX_PORT").ok();
        let configured = if environment.is_some() {
            None
        } else {
            let path = local_server::configuration_path().map_err(ToolError::Configuration)?;
            let document =
                local_server::read_configuration(&path).map_err(ToolError::Configuration)?;
            local_server::configured_port(&document, &path).map_err(ToolError::Configuration)?
        };
        local_server::resolve_port(None, environment.as_deref(), configured)
            .map_err(ToolError::Configuration)
    }

    pub(crate) async fn connect(&self) -> Result<Connection, ToolError> {
        let mut connection = self.connection.lock().await;
        if let Some(connection) = connection.as_ref() {
            return Ok(connection.clone());
        }
        let port = self.port()?;
        let client = local_server::connect(port)
            .await
            .map_err(|source| ToolError::Connect { port, source })?;
        let connected = Connection { port, client };
        *connection = Some(connected.clone());
        Ok(connected)
    }
}

impl Connection {
    /// Opens the server's stream transport; close it once the feeds it opened are read.
    pub(crate) async fn feeds(&self) -> Result<Feeds, ToolError> {
        let bootstrap = self
            .client
            .connections()
            .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
            .await
            .map_err(ToolError::rpc)?
            .into_inner();
        StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{}", self.port))
            .await
            .map(Feeds)
            .map_err(|source| ToolError::Stream {
                feed: "stream connection",
                source,
            })
    }
}

/// One stream transport carrying the server's feeds, each read once.
pub(crate) struct Feeds(StreamConnection);

impl Feeds {
    pub(crate) async fn close(self) {
        self.0.close().await;
    }

    /// The first message of the feed `request` opens.
    pub(crate) async fn first<T: prost::Message + Default>(
        &self,
        feed: &'static str,
        request: pb::stream_open::Request,
    ) -> Result<T, ToolError> {
        let mut stream = self.open(feed, request).await?;
        next_message(feed, &mut stream, FEED_FIRST_MESSAGE_WAIT_MAX).await
    }

    /// Every agent this machine knows. Unless `local_only`, it waits a bounded time for hosts
    /// whose agents are still pending and returns them as pending once that time passes.
    pub(crate) async fn agents(&self, local_only: bool) -> Result<AgentsSnapshot, ToolError> {
        let mut watch = self.watch_agents(local_only).await?;
        let mut snapshot = watch.first().await?;
        let deadline = Instant::now() + HOST_AGENTS_WAIT_MAX;
        while has_pending_hosts(&snapshot) {
            match watch.next_before(deadline).await? {
                Some(next) => snapshot = next,
                None => break,
            }
        }
        Ok(snapshot)
    }

    /// The agents feed of this machine, and unless `local_only` of its hosts, read snapshot by
    /// snapshot.
    pub(crate) async fn watch_agents(&self, local_only: bool) -> Result<AgentsWatch, ToolError> {
        self.open(
            AGENTS_FEED,
            pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
                local_only,
                ..pb::WatchAgentsRequest::default()
            }),
        )
        .await
        .map(AgentsWatch)
    }

    async fn open(
        &self,
        feed: &'static str,
        request: pb::stream_open::Request,
    ) -> Result<ClientStream, ToolError> {
        self.0
            .open(request)
            .await
            .map_err(|source| ToolError::Stream { feed, source })
    }
}

/// An agents feed, each message a complete snapshot that replaces the one before.
pub(crate) struct AgentsWatch(ClientStream);

impl AgentsWatch {
    /// The snapshot the feed opens with.
    pub(crate) async fn first(&mut self) -> Result<AgentsSnapshot, ToolError> {
        decode_agents(next_message(AGENTS_FEED, &mut self.0, FEED_FIRST_MESSAGE_WAIT_MAX).await?)
    }

    /// The next snapshot, or `None` once `deadline` passes, even while snapshots keep arriving.
    pub(crate) async fn next_before(
        &mut self,
        deadline: Instant,
    ) -> Result<Option<AgentsSnapshot>, WatchError> {
        match before(deadline, self.0.message::<pb::WatchAgentsResponse>()).await {
            None => Ok(None),
            Some(Ok(Some(response))) => AgentsSnapshot::try_from(response)
                .map(Some)
                .map_err(WatchError::Invalid),
            Some(Ok(None)) => Err(WatchError::Closed),
            Some(Err(source)) => Err(WatchError::Failed(source)),
        }
    }
}

/// Why an agents feed stopped after its first snapshot, without what a caller can do about it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum WatchError {
    #[error("the agents feed failed: {0}")]
    Failed(#[source] StreamError),
    #[error("the agents feed closed early")]
    Closed,
    #[error("mimux-server sent invalid agents: {0}")]
    Invalid(#[source] mimux_wire::DecodeModelError),
}

impl From<WatchError> for ToolError {
    fn from(error: WatchError) -> Self {
        match error {
            WatchError::Failed(source) => Self::Stream {
                feed: AGENTS_FEED,
                source,
            },
            WatchError::Closed => Self::StreamEnded(AGENTS_FEED),
            WatchError::Invalid(source) => Self::InvalidResponse {
                what: "agents",
                source,
            },
        }
    }
}

/// What `future` yields before `deadline`, or `None` once it passes. The deadline is checked
/// before polling, since a timeout polls first and a feed with a message always ready would
/// otherwise never end a loop.
async fn before<T>(deadline: Instant, future: impl Future<Output = T>) -> Option<T> {
    if Instant::now() >= deadline {
        return None;
    }
    tokio::time::timeout_at(deadline, future).await.ok()
}

async fn next_message<T: prost::Message + Default>(
    feed: &'static str,
    stream: &mut ClientStream,
    wait_max: Duration,
) -> Result<T, ToolError> {
    tokio::time::timeout(wait_max, stream.message::<T>())
        .await
        .map_err(|_| ToolError::StreamTimeout(feed))?
        .map_err(|source| ToolError::Stream { feed, source })?
        .ok_or(ToolError::StreamClosed(feed))
}

fn decode_agents(response: pb::WatchAgentsResponse) -> Result<AgentsSnapshot, ToolError> {
    AgentsSnapshot::try_from(response).map_err(|source| ToolError::InvalidResponse {
        what: "agents",
        source,
    })
}

fn has_pending_hosts(snapshot: &AgentsSnapshot) -> bool {
    snapshot
        .remote_hosts
        .iter()
        .any(|host| host.observation == RemoteHostAgentsObservation::Pending)
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt as _;

    use super::*;

    #[test]
    fn a_passed_deadline_ends_the_wait_even_when_a_message_is_ready() {
        let passed = Instant::now();
        assert_eq!(
            before(passed, std::future::ready(7)).now_or_never(),
            Some(None)
        );
    }
}
