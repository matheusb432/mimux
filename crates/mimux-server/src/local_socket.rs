//! Serves core and every module that started on mimux-server's local socket, which the socket's
//! file permissions keep to this user: pwf's and gtl's clients reach their modules there.

use std::{future::Future, path::Path, time::Duration};

use anyhow::Context as _;
use mimux_local_transport::{LocalEndpoint, LocalListener};

const LISTENER_PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// A server this one replaces can still hold the socket for a moment after it was told to stop.
const LISTENER_BIND_ATTEMPTS: u32 = 10;
const LISTENER_BIND_RETRY: Duration = Duration::from_millis(500);
/// The directory in a hermetic server's data root that holds its socket.
const HERMETIC_RUNTIME_DIRECTORY_NAME: &str = "runtime";

/// The socket's location: the user's runtime directory, or `MIMUX_RUNTIME_DIR`, unless the
/// server is hermetic, which keeps it in its data root and ignores the variable.
pub(crate) fn endpoint(hermetic: bool, data_root: &Path) -> anyhow::Result<LocalEndpoint> {
    let endpoint = if hermetic {
        LocalEndpoint::from_root(data_root.join(HERMETIC_RUNTIME_DIRECTORY_NAME))
    } else {
        LocalEndpoint::from_environment()
    };
    endpoint.context("locating mimux-server's local socket")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hermetic_server_keeps_its_socket_in_its_data_root() {
        let data_root = Path::new("/repo/.run/dev-state/data");

        assert_eq!(
            endpoint(true, data_root).unwrap().path(),
            Path::new("/repo/.run/dev-state/data/runtime/mimux.sock")
        );
    }
}
