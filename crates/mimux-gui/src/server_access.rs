//! How the window reaches its server: one authenticated gRPC client, the streaming
//! connections it bootstraps, and the [`ServerLink`] that reports whether the server answers.

use mimux_client::{MimuxClient, RpcError, local_server, request, streaming::StreamConnection};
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

/// Whether `error` can pass once the local server starts or answers again: no server answered,
/// its host credential file is not written yet, or a request timed out or found the server
/// unavailable. Any other failure is the server refusing the window, as on a rejected credential.
#[must_use]
pub fn can_retry(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        if let Some(error) = cause.downcast_ref::<local_server::LocalServerError>() {
            return match error {
                local_server::LocalServerError::Unreachable(_) => true,
                local_server::LocalServerError::CredentialMissing { error, .. } => {
                    error.kind() == std::io::ErrorKind::NotFound
                }
                _ => false,
            };
        }
        cause.is::<tokio::time::error::Elapsed>()
            || cause.is::<tonic::transport::Error>()
            || cause
                .downcast_ref::<RpcError>()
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
    pub fn loopback(
        port: u16,
        credential: &ConnectionCredential,
    ) -> Result<Self, ServerAccessError> {
        Self::loopback_sharing(port, credential, ServerLink::default())
    }

    /// As [`Self::loopback`], reporting to `link`, which a window follows from before it first
    /// reached its server.
    pub fn loopback_sharing(
        port: u16,
        credential: &ConnectionCredential,
        link: ServerLink,
    ) -> Result<Self, ServerAccessError> {
        let endpoint = format!("http://127.0.0.1:{port}");
        Ok(Self {
            origin: ConnectionOrigin::parse(&endpoint).map_err(|_| ServerAccessError::Origin)?,
            authorization: format!("Bearer {}", credential.expose())
                .parse()
                .map_err(|_| ServerAccessError::Credential)?,
            endpoint,
            link,
        })
    }

    /// Shared by every clone, so the window learns what the task following the server finds.
    #[must_use]
    pub const fn link(&self) -> &ServerLink {
        &self.link
    }

    /// Connects a gRPC client; its channel reconnects on its own after transport failures.
    pub async fn connect(&self) -> Result<MimuxClient, tonic::transport::Error> {
        MimuxClient::connect_authenticated(self.endpoint.clone(), self.authorization.clone()).await
    }

    /// Connects to the git module's viewer services on the same listener and credential.
    ///
    /// # Errors
    ///
    /// Returns why the git module did not answer, or answered with another protocol.
    pub async fn connect_git_viewer(
        &self,
    ) -> Result<gtl_client::ViewerClient, gtl_client::ViewerClientError> {
        gtl_client::ViewerClient::connect_authenticated(
            self.endpoint.clone(),
            gtl_client::ChannelAuthorization::bearer(self.authorization.clone()),
        )
        .await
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
        let credential = |kind| {
            anyhow::Error::new(local_server::LocalServerError::CredentialMissing {
                path: "host-credential".into(),
                error: std::io::Error::from(kind),
            })
        };
        assert!(can_retry(&rpc(tonic::Status::unavailable("restarting"))));
        assert!(can_retry(
            &anyhow::Error::new(tonic::Status::deadline_exceeded("slow")).context("reading")
        ));
        assert!(can_retry(&credential(std::io::ErrorKind::NotFound)));
        assert!(!can_retry(&credential(
            std::io::ErrorKind::PermissionDenied
        )));
        assert!(!can_retry(&rpc(tonic::Status::unauthenticated("wrong"))));
        assert!(!can_retry(
            &Err::<(), _>(anyhow::anyhow!("the desktop requires the tmux lifecycle"))
                .context("starting the quake")
                .unwrap_err()
        ));
    }
}
