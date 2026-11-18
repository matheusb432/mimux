use std::time::Duration;

use mimux_client::{MimuxClient, mount_app_request};
use mimux_models::{
    ProjectId,
    apps::{AppId, AppLink},
    connections::ConnectionCredential,
};
use mimux_wire::pb::{self, ErrorReason};

use crate::shared::grpc::RequestError;

/// Why an app could not be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppMountFailure {
    /// The computer's configuration lists no such app.
    NotConfigured,
    /// The project is gone or paused.
    ProjectUnavailable,
    /// The project's folder cannot scope an app.
    ProjectPathUnusable,
    /// Nothing answers on the app's socket and mimux may not start it now.
    Stopped,
    StartFailed,
    Unreachable,
    Request(RequestError),
}

impl From<RequestError> for AppMountFailure {
    fn from(error: RequestError) -> Self {
        let reason = error
            .api_detail()
            .and_then(|detail| ErrorReason::try_from(detail.reason).ok());
        match reason {
            Some(ErrorReason::AppNotFound) => Self::NotConfigured,
            Some(ErrorReason::ProjectNotFound) => Self::ProjectUnavailable,
            Some(ErrorReason::AppProjectPathUnusable) => Self::ProjectPathUnusable,
            Some(ErrorReason::AppStopped) => Self::Stopped,
            Some(ErrorReason::AppStartFailed) => Self::StartFailed,
            Some(ErrorReason::AppUnreachable) => Self::Unreachable,
            _ => Self::Request(error),
        }
    }
}

/// The grant a frame loads through.
pub(crate) struct AppMountGrant {
    pub(crate) credential: ConnectionCredential,
    /// How long ago the server issued it: a mount may answer with a grant an earlier one got.
    pub(crate) age: Duration,
}

/// Opens `app` at `link` for this device, scoped to `project` when given, and returns the grant
/// its frame loads through. The server starts the app first when its socket does not answer.
pub(crate) async fn mount_app(
    grpc_client: &MimuxClient,
    app: &AppId,
    link: &AppLink,
    project: Option<&ProjectId>,
) -> Result<AppMountGrant, AppMountFailure> {
    let response = grpc_client
        .apps()
        .mount_app(mount_app_request(pb::MountAppRequest {
            app_id: app.to_string(),
            link: link.to_string(),
            project_id: project.map(ToString::to_string),
        }))
        .await
        .map_err(|status| AppMountFailure::from(RequestError::from(status)))?
        .into_inner();
    mimux_wire::apps::decode_mounted_url(&response.url)
        .map(|(credential, _)| AppMountGrant {
            credential,
            age: Duration::from_millis(response.grant_age_ms),
        })
        .ok_or_else(|| AppMountFailure::Request(RequestError::invalid_response()))
}

#[cfg(test)]
mod tests {
    use mimux_wire::pb::ErrorDetail;

    use super::*;

    fn api(reason: ErrorReason) -> RequestError {
        RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: reason.into(),
                ..ErrorDetail::default()
            }),
        }
    }

    #[test]
    fn mount_errors_name_the_state_the_frame_shows() {
        for (reason, expected) in [
            (ErrorReason::AppNotFound, AppMountFailure::NotConfigured),
            (
                ErrorReason::ProjectNotFound,
                AppMountFailure::ProjectUnavailable,
            ),
            (
                ErrorReason::AppProjectPathUnusable,
                AppMountFailure::ProjectPathUnusable,
            ),
            (ErrorReason::AppStopped, AppMountFailure::Stopped),
            (ErrorReason::AppStartFailed, AppMountFailure::StartFailed),
            (ErrorReason::AppUnreachable, AppMountFailure::Unreachable),
        ] {
            assert_eq!(AppMountFailure::from(api(reason)), expected, "{reason:?}");
        }
        assert_eq!(
            AppMountFailure::from(RequestError::Timeout),
            AppMountFailure::Request(RequestError::Timeout)
        );
    }
}
