//! Serves core and every module that started on mimux-server's local socket, which the socket's
//! file permissions keep to this user: pwf's and gtl's clients reach their modules there.

use std::{future::Future, time::Duration};

use anyhow::Context as _;
use mimux_local_transport::{ConfiguredServerPort, LocalEndpoint, LocalListener};

const LISTENER_PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// A server this one replaces can still hold the socket for a moment after it was told to stop.
const LISTENER_BIND_ATTEMPTS: u32 = 10;
const LISTENER_BIND_RETRY: Duration = Duration::from_millis(500);
/// The socket of the instance the loopback listener's bound `port` names, hermetic servers
/// included.
pub(crate) fn endpoint(port: u16) -> anyhow::Result<LocalEndpoint> {
    let port = ConfiguredServerPort::try_new(port)
        .context("naming mimux-server's instance by its listener port")?;
    LocalEndpoint::for_port(port).context("locating mimux-server's local socket")
}

/// Binds the socket, waiting a bounded while for a server this one replaces to let it go.
pub(crate) async fn bind(endpoint: &LocalEndpoint) -> anyhow::Result<LocalListener> {
    let mut attempt = 1;
    loop {
        match LocalListener::bind(endpoint, LISTENER_PROBE_TIMEOUT).await {
            Ok(listener) => return Ok(listener),
            Err(error) if attempt < LISTENER_BIND_ATTEMPTS => {
                tracing::debug!(%error, attempt, "mimux-server's local socket is not free yet");
                attempt += 1;
                tokio::time::sleep(LISTENER_BIND_RETRY).await;
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "binding mimux-server's local socket {}",
                        endpoint.path().display()
                    )
                });
            }
        }
    }
}

/// Serves `router` on `listener` until `shutdown` completes, then lets the open requests finish
/// within `shutdown_grace_period`.
pub(crate) async fn serve(
    listener: LocalListener,
    router: axum::Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
    shutdown_grace_period: Duration,
) -> anyhow::Result<()> {
    let (incoming, _ownership) = listener.into_parts();
    let (shutdown_started_sender, shutdown_started_receiver) = tokio::sync::oneshot::channel();
    let server = tonic::transport::Server::builder()
        .add_routes(tonic::service::Routes::from(router))
        .serve_with_incoming_shutdown(incoming, async move {
            shutdown.await;
            let _ = shutdown_started_sender.send(());
        });
    tokio::pin!(server);
    let result = tokio::select! {
        result = &mut server => result,
        _ = shutdown_started_receiver => {
            let Ok(result) = tokio::time::timeout(shutdown_grace_period, &mut server).await else {
                tracing::warn!(
                    shutdown_grace_period = ?shutdown_grace_period,
                    "requests on the local socket exceeded the shutdown grace period"
                );
                return Ok(());
            };
            result
        }
    };
    result.context("serving mimux-server's local socket")
}
