//! How the window reaches its server: one gRPC client on the local socket of the instance its
//! port names, the streaming connections it bootstraps, and the [`ServerLink`] that reports
//! whether the server answers.

use mimux_client::{
    MimuxClient, RpcError,
    local_server::{self, LocalEndpoint, LocalServerError},
    request,
    streaming::StreamConnection,
};
use mimux_models::connections::{ConfiguredServerPort, ConnectionOrigin};
use mimux_wire::pb;

use crate::{
    desktop::client::SessionStartError,
    server_link::ServerLink,
    tab_terminal::{HiddenRemoteStream, TerminalStreamConnector},
};

/// The local server a window belongs to: its instance's local socket, which carries the window's
/// gRPC as this computer's own, and the loopback origin its streaming connections present.
#[derive(Clone)]
pub struct ServerAccess {
    endpoint: LocalEndpoint,
    origin: ConnectionOrigin,
    link: ServerLink,
}

#[derive(Debug, thiserror::Error)]
pub enum ServerAccessError {
    #[error("locating the socket of the Mimux server on port {port} failed")]
    SocketUnlocatable {
        port: ConfiguredServerPort,
        #[source]
        error: std::io::Error,
    },
    #[error("the server origin is invalid")]
    Origin,
}

#[derive(Debug, thiserror::Error)]
pub enum OpenStreamConnectionError {
    #[error("requesting a stream connection: {0}")]
    Bootstrap(#[from] RpcError),
    #[error(transparent)]
    Stream(#[from] mimux_client::streaming::StreamError),
}

/// Whether `error` can pass once the local server starts or answers again: no server answered on
/// its socket, or a request timed out or found the server unavailable. Any other failure is the
/// server refusing the window, as when it lacks the terminal lifecycle the window needs.
#[must_use]
pub fn can_retry(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        if let Some(error) = cause.downcast_ref::<LocalServerError>() {
            return matches!(error, LocalServerError::Unreachable(_));
        }
        cause.is::<tokio::time::error::Elapsed>()
            || cause.is::<tonic::transport::Error>()
            || cause
                .downcast_ref::<RpcError>()
                .is_some_and(|error| code_can_retry(error.code()))
            || cause
                .downcast_ref::<SessionStartError>()
                .is_some_and(|error| code_can_retry(error.code()))
            || cause
                .downcast_ref::<tonic::Status>()
                .is_some_and(|status| code_can_retry(status.code()))
    })
}

const fn code_can_retry(code: tonic::Code) -> bool {
    matches!(
        code,
        tonic::Code::Unavailable | tonic::Code::DeadlineExceeded
    )
}

impl ServerAccess {
    /// The instance `port` names, at the socket [`LocalEndpoint::for_port`] locates.
    pub fn for_port(port: ConfiguredServerPort) -> Result<Self, ServerAccessError> {
        Self::for_port_sharing(port, ServerLink::default())
    }

    /// As [`Self::for_port`], reporting to `link`, which a window follows from before it first
    /// reached its server.
    pub fn for_port_sharing(
        port: ConfiguredServerPort,
        link: ServerLink,
    ) -> Result<Self, ServerAccessError> {
        let endpoint = LocalEndpoint::for_port(port)
            .map_err(|error| ServerAccessError::SocketUnlocatable { port, error })?;
        Self::new(endpoint, port, link)
    }

    /// The instance `port` names, reached at `endpoint`, such as a test server's socket.
    pub fn new(
        endpoint: LocalEndpoint,
        port: ConfiguredServerPort,
        link: ServerLink,
    ) -> Result<Self, ServerAccessError> {
        let origin = ConnectionOrigin::parse(&format!("http://127.0.0.1:{port}"))
            .map_err(|_| ServerAccessError::Origin)?;
        Ok(Self {
            endpoint,
            origin,
            link,
        })
    }

    /// Shared by every clone, so the window learns what the task following the server finds.
    #[must_use]
    pub const fn link(&self) -> &ServerLink {
        &self.link
    }

    /// Connects a gRPC client; its channel reconnects on its own after transport failures.
    pub async fn connect(&self) -> Result<MimuxClient, LocalServerError> {
        local_server::connect_endpoint(&self.endpoint).await
    }

    /// Connects to the git module's viewer services on the same socket.
    ///
    /// # Errors
    ///
    /// Returns why the git module did not answer, or answered with another protocol.
    pub async fn connect_git_viewer(
        &self,
    ) -> Result<gtl_client::ViewerClient, gtl_client::ViewerClientError> {
        gtl_client::ViewerClient::connect(&self.endpoint).await
    }

    /// Opens a streaming connection that carries any number of subscription streams.
    pub async fn open_stream_connection(
        &self,
        client: &MimuxClient,
    ) -> Result<StreamConnection, OpenStreamConnectionError> {
        let bootstrap = client
            .connections()
            .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        Ok(StreamConnection::connect(bootstrap, self.origin.as_str()).await?)
    }

    /// Opens the window's terminal streams; `hidden_remote` is the window role's choice for
    /// hidden tabs on other hosts.
    #[must_use]
    pub fn terminal_connector(
        &self,
        client: MimuxClient,
        hidden_remote: HiddenRemoteStream,
    ) -> TerminalStreamConnector {
        TerminalStreamConnector::new(client, self.origin.clone())
            .with_remote_hosts(self.link.remote_hosts())
            .with_hidden_remote_stream(hidden_remote)
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;

    use super::*;

    #[test]
    fn a_server_that_is_down_or_slow_can_be_retried_and_one_that_refuses_cannot() {
        let rpc = |status: tonic::Status| {
            anyhow::Error::new(RpcError::from_status(&status)).context("listing profiles")
        };
        let no_socket = anyhow::Error::new(LocalServerError::Unreachable(
            local_server::ConnectError::NoServerOnPort {
                port: ConfiguredServerPort::DEFAULT,
                path: "/run/user/1000/mimux/7681/mimux.sock".into(),
            },
        ))
        .context("connecting the terminal client");
        assert!(can_retry(&rpc(tonic::Status::unavailable("restarting"))));
        assert!(can_retry(
            &anyhow::Error::new(tonic::Status::deadline_exceeded("slow")).context("reading")
        ));
        assert!(can_retry(&no_socket));
        assert!(!can_retry(&rpc(tonic::Status::unauthenticated("wrong"))));
        assert!(!can_retry(
            &Err::<(), _>(anyhow::anyhow!("the desktop requires the tmux lifecycle"))
                .context("starting the quake")
                .unwrap_err()
        ));
    }
}
