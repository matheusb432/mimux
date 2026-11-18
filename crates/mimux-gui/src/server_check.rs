use std::time::Duration;

use anyhow::Context as _;
use mimux_client::{local_server, request};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::pb;

/// Bounds the connection and the profile listing together.
const CHECK_DURATION_MAX: Duration = Duration::from_secs(10);

/// Connects with the host credential and lists profiles before desktop initialization. Errors
/// explain failed connections, missing or rejected credentials, and unknown profile names or ids;
/// startup can offer recovery for the failures [`mimux_gui::server_access::can_retry`] accepts.
pub(crate) fn check(port: ConfiguredServerPort, profile: Option<&str>) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting the connection runtime")?;
    let profiles = runtime
        .block_on(async { tokio::time::timeout(CHECK_DURATION_MAX, list_profiles(port)).await })
        .with_context(|| {
            format!(
                "the Mimux server on port {port} did not answer within {} seconds",
                CHECK_DURATION_MAX.as_secs()
            )
        })??;
    let Some(profile) = profile else {
        return Ok(());
    };
    anyhow::ensure!(
        profiles
            .iter()
            .any(|candidate| candidate.name == profile
                || candidate.profile_id.to_string() == profile),
        "the Mimux server on port {port} has no profile named `{profile}`"
    );
    Ok(())
}

async fn list_profiles(port: ConfiguredServerPort) -> anyhow::Result<Vec<pb::Profile>> {
    let client = local_server::connect(port).await.map_err(|error| {
        let context = if matches!(error, local_server::LocalServerError::Unreachable(_)) {
            format!(
                "no Mimux server answers on port {port}; start it with `mimux up` or pass the port of a running one with `--port`"
            )
        } else {
            "authenticating to the local Mimux server".to_owned()
        };
        anyhow::Error::new(error).context(context)
    })?;
    let response = client
        .profiles()
        .list_profiles(request(pb::ListProfilesRequest {}))
        .await
        .map_err(|status| match status.code() {
            tonic::Code::Unauthenticated | tonic::Code::PermissionDenied => anyhow::anyhow!(
                "the Mimux server on port {port} rejected the host credential; it may belong to another server's data directory"
            ),
            _ => anyhow::Error::new(mimux_client::RpcError::from(status))
                .context(format!("listing profiles on the Mimux server on port {port}")),
        })?;
    Ok(response.into_inner().profiles)
}
