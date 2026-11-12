//! How the window reaches its server: one authenticated gRPC client, the streaming
//! connections it bootstraps, and the [`ServerLink`] that reports whether the server answers.

use mimux_client::{MimuxClient, RpcError, request, streaming::StreamConnection};
use mimux_models::connections::{ConnectionCredential, ConnectionOrigin};
use mimux_wire::pb;
use tonic::metadata::{Ascii, MetadataValue};

use crate::{
    server_link::ServerLink,
    tab_terminal::{HiddenRemoteStream, TerminalStreamConnector},
};

/// The loopback server a window belongs to and the host credential it presents.
#[derive(Clone)]
pub struct ServerAccess {
    endpoint: String,
    origin: ConnectionOrigin,
    authorization: MetadataValue<Ascii>,
    link: ServerLink,
}

#[derive(Debug, thiserror::Error)]
pub enum ServerAccessError {
    #[error("the host credential cannot be sent as a header")]
    Credential,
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

impl ServerAccess {
    pub fn loopback(
        port: u16,
        credential: &ConnectionCredential,
    ) -> Result<Self, ServerAccessError> {
        let endpoint = format!("http://127.0.0.1:{port}");
        Ok(Self {
            origin: ConnectionOrigin::parse(&endpoint).map_err(|_| ServerAccessError::Origin)?,
            authorization: format!("Bearer {}", credential.expose())
                .parse()
                .map_err(|_| ServerAccessError::Credential)?,
            endpoint,
            link: ServerLink::default(),
        })
    }

    /// Shared by every clone, so the window learns what the task following the server finds.
    #[must_use]
    pub const fn link(&self) -> &ServerLink {
        &self.link
    }

    /// The same server behind a link of its own, for a task whose reach no window shows, so its
    /// losses and the hosts it hears of stay out of the window's link.
    #[must_use]
    pub fn with_separate_link(&self) -> Self {
        Self {
            link: ServerLink::default(),
            ..self.clone()
        }
    }

    /// Connects a gRPC client; its channel reconnects on its own after transport failures.
    pub async fn connect(&self) -> Result<MimuxClient, tonic::transport::Error> {
        MimuxClient::connect_authenticated(self.endpoint.clone(), self.authorization.clone()).await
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
