use std::{path::PathBuf, time::Duration};

use anyhow::Context as _;
use gtl_client::GtlClient;
use tokio::time::timeout;

use crate::{cli::ServerCommand, failure::Refusal};

const RPC_PROBE_TIMEOUT: Duration = Duration::from_secs(6);

pub(crate) fn run(command: &ServerCommand) -> anyhow::Result<String> {
    match command {
        ServerCommand::Install | ServerCommand::Start | ServerCommand::Restart => Err(Refusal(
            "mimux-server hosts gtl's server as its git module; start it with `mimux up`".into(),
        )
        .into()),
        ServerCommand::Uninstall | ServerCommand::Stop => Err(Refusal(
            "mimux-server hosts gtl's server as its git module; stop it with `mimux down`".into(),
        )
        .into()),
        ServerCommand::Status => Ok(status()),
    }
}

fn status() -> String {
    let probe = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(anyhow::Error::from)
        .and_then(|runtime| runtime.block_on(probe_rpc()));
    let (health, version, endpoint) = match probe {
        Ok(info) => (
            "serving",
            if info.server_version.is_empty() {
                "unknown".into()
            } else {
                info.server_version
            },
            format!("\nendpoint: {}", info.endpoint.display()),
        ),
        Err(error) => (
            "unavailable",
            "unknown".into(),
            format!("\nhealth detail: {error:#}\nRun `gtl doctor` for recovery actions."),
        ),
    };
    format!(
        "host: mimux-server's git module\nhealth: {health}\nclient version: {}\nserver version: {version}{endpoint}",
        env!("CARGO_PKG_VERSION")
    )
}

pub(super) struct RpcInfo {
    pub(super) server_version: String,
    pub(super) endpoint: PathBuf,
}

/// Reads the git module's version through gtl's local socket.
pub(super) async fn probe_rpc() -> anyhow::Result<RpcInfo> {
    timeout(RPC_PROBE_TIMEOUT, async {
        let client = GtlClient::connect_local().await?;
        let info = client.get_viewer_server_info().await?;
        Ok::<_, anyhow::Error>(RpcInfo {
            server_version: info.server_version().into(),
            endpoint: client.endpoint().path().to_path_buf(),
        })
    })
    .await
    .context("the git module's RPC probe timed out after 6 seconds")?
}
