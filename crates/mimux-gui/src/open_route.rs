//! Which window `mimux-gui open` hands a session to before any window starts or raises: the quake
//! window for a running session outside every project, which it keeps among its own, and else the
//! session window, which also says why a session cannot open.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ghostty::{ports::DesktopClient, quake_sessions};
use mimux_client::local_server;
use mimux_gui::{
    desktop::client::RpcDesktopClient, server_access::ServerAccess,
    window_shell::agents::agent_tab_session,
};
use mimux_models::{HostSession, connections::ConfiguredServerPort};

use crate::window_role::WindowRole;

/// Bounds reading where the session belongs, so a slow server delays the open only this long.
const ROUTE_DURATION_MAX: Duration = Duration::from_secs(3);

/// The window that shows `session`; the session window when the server cannot say where it
/// belongs, as when no server answers and the session window's recovery panel takes over.
pub(crate) fn window_role_for_open(
    port: ConfiguredServerPort,
    session: &HostSession,
) -> WindowRole {
    match runs_outside_every_project(port, session) {
        Ok(true) => WindowRole::Quake,
        Ok(false) => WindowRole::Main,
        Err(error) => {
            eprintln!(
                "mimux-gui: opening {session} in the session window, since where it belongs was not read: {error:#}"
            );
            WindowRole::Main
        }
    }
}

fn runs_outside_every_project(
    port: ConfiguredServerPort,
    session: &HostSession,
) -> anyhow::Result<bool> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting the connection runtime")?;
    let shown = agent_tab_session(session.clone());
    let read = async {
        let credential = local_server::read_host_credential()?;
        let client = RpcDesktopClient::connect(ServerAccess::loopback(port.get(), &credential)?)
            .await
            .context("connecting to the Mimux server")?;
        let profile = match client.active_profile().await? {
            Some(profile) => profile,
            None => client
                .profiles()
                .await?
                .first()
                .context("the Mimux server has no profile")?
                .id(),
        };
        let (catalog, local_sessions) =
            tokio::try_join!(client.catalog(profile), client.local_sessions())?;
        anyhow::Ok(quake_sessions::runs_outside_every_project(
            &shown,
            &local_sessions,
            &catalog,
        ))
    };
    runtime
        .block_on(async { tokio::time::timeout(ROUTE_DURATION_MAX, read).await })
        .with_context(|| {
            format!(
                "the Mimux server on port {port} did not answer within {} seconds",
                ROUTE_DURATION_MAX.as_secs()
            )
        })?
}
