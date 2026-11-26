use std::pin::pin;

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use mimux_models::{connections::ConnectionCredential, files::FilePreviewPath};
use mimux_wire::{
    file_preview::{self, FilePreviewRequest},
    pb::{ErrorDetail, ErrorReason},
};
use wasm_bindgen::JsCast as _;
use wasm_bindgen_futures::JsFuture;

use crate::{shared::grpc::RequestError, views::connections::gateway::Gateway};

/// A mount authorizes the path without reading the file, so it gets an ordinary request's
/// deadline; without one, a dead mobile link leaves the preview loading until the browser gives up.
const PREVIEW_MOUNT_TIMEOUT_MS: u32 = 15_000;

/// Asks the box in use for a grant to frame `path`, failing with a timeout when it does not
/// answer within [`PREVIEW_MOUNT_TIMEOUT_MS`].
pub(crate) async fn open(
    gateway: Gateway,
    path: String,
) -> Result<(ConnectionCredential, FilePreviewPath), RequestError> {
    match select(
        pin!(mount(gateway, path)),
        TimeoutFuture::new(PREVIEW_MOUNT_TIMEOUT_MS),
    )
    .await
    {
        Either::Left((mounted, _)) => mounted,
        Either::Right(((), _)) => Err(RequestError::Timeout),
    }
}

async fn mount(
    gateway: Gateway,
    path: String,
) -> Result<(ConnectionCredential, FilePreviewPath), RequestError> {
    let window = web_sys::window().ok_or(RequestError::Transport)?;
    let request = web_sys::RequestInit::new();
    request.set_referrer_policy(web_sys::ReferrerPolicy::Origin);
    request.set_credentials(web_sys::RequestCredentials::Include);
    if let Some(credential) =
        crate::views::connections::device_credential::credential_for(&gateway.origin_untracked())
    {
        let headers = web_sys::Headers::new().map_err(|_| RequestError::Transport)?;
        headers
            .set("authorization", &format!("Bearer {}", credential.expose()))
            .map_err(|_| RequestError::Transport)?;
        request.set_headers(&headers);
    }
    let url = gateway.url(&FilePreviewRequest { path: path.clone() }.mount_url());
    let response = JsFuture::from(window.fetch_with_str_and_init(&url, &request))
        .await
        .map_err(|_| RequestError::Transport)?
        .dyn_into::<web_sys::Response>()
        .map_err(|_| RequestError::InvalidResponse)?;
    if !response.ok() {
        if response.status() == 401 {
            return Err(RequestError::Unauthenticated);
        }
        let reason = match response.status() {
            400 => ErrorReason::NotFile,
            403 => ErrorReason::AccessDenied,
            404 => ErrorReason::NotFound,
            413 => ErrorReason::FileTooLarge,
            429 => ErrorReason::Busy,
            _ => ErrorReason::Unexpected,
        };
        return Err(RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: reason.into(),
                path: Some(path),
                ..ErrorDetail::default()
            }),
        });
    }
    let body = JsFuture::from(response.text().map_err(|_| RequestError::InvalidResponse)?)
        .await
        .map_err(|_| RequestError::Transport)?
        .as_string()
        .ok_or(RequestError::InvalidResponse)?;
    file_preview::decode_mounted_url(&body).ok_or(RequestError::InvalidResponse)
}
