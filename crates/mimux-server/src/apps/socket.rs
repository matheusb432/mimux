//! Mimux's own requests to an app's socket, outside any grant: its items feed, its icon, and
//! revealing a link in the app's window.

use std::time::Duration;

use anyhow::{Context as _, bail};
use axum::http::{Request, Response, StatusCode, header};
use bytes::Bytes;
use http_body_util::{BodyExt as _, Empty, Full, Limited};
use hyper::body::{Body, Incoming};
use hyper_util::rt::TokioIo;
use mimux_application::ports::AppSocketError;
use mimux_models::apps::{
    AppActivationToken, AppLink, AppSocketPath,
    items::{AppIcon, AppIconFormat},
};
use mimux_wire::apps::{self, items_feed};
use thiserror::Error;

use crate::http::apps::AbortOnDrop;

/// How long an app may take to answer one of mimux's requests with its headers.
const RESPONSE_HEADERS_TIMEOUT: Duration = Duration::from_secs(30);
/// How long reading an icon's bytes may take once its headers arrive.
const ICON_BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// How long an app may take to answer a reveal, which it answers once it asked its window.
const REVEAL_RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);

/// An app's answer, with the connection task that carries its body.
pub(crate) struct AppResponse {
    pub(crate) response: Response<Incoming>,
    _connection: AbortOnDrop,
}

#[derive(Debug, Error)]
pub(crate) enum AppRequestError {
    #[error(transparent)]
    Socket(#[from] AppSocketError),
    #[error(transparent)]
    Http(#[from] anyhow::Error),
}

/// Sends `request` on a connection of its own, waiting `timeout` for the answer's headers.
async fn send<B>(
    socket: &AppSocketPath,
    request: Request<B>,
    timeout: Duration,
) -> Result<AppResponse, AppRequestError>
where
    B: Body + Send + 'static,
    B::Data: Send,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let stream = mimux_infra::apps::connect(socket).await?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .context("starting HTTP on the app's socket")?;
    let connection = AbortOnDrop(tokio::spawn(async move {
        if let Err(error) = connection.await {
            tracing::debug!(%error, "app connection ended");
        }
    }));
    let response = tokio::time::timeout(timeout, sender.send_request(request))
        .await
        .with_context(|| {
            format!(
                "the app sent no headers within {} seconds",
                timeout.as_secs()
            )
        })?
        .context("the app sent no response")?;
    Ok(AppResponse {
        response,
        _connection: connection,
    })
}

async fn get(
    socket: &AppSocketPath,
    path: &str,
    accept: &'static str,
) -> anyhow::Result<AppResponse> {
    let request = Request::get(path)
        .header(header::HOST, "localhost")
        .header(header::ACCEPT, accept)
        .header(apps::APPS_VERSION_HEADER, apps::APPS_VERSION)
        .body(Empty::<Bytes>::new())?;
    Ok(send(socket, request, RESPONSE_HEADERS_TIMEOUT).await?)
}

/// Opens the items feed, refusing anything but a `200` event stream.
pub(crate) async fn open_items_feed(socket: &AppSocketPath) -> anyhow::Result<AppResponse> {
    let answer = get(socket, items_feed::ITEMS_FEED_PATH, "text/event-stream").await?;
    let status = answer.response.status();
    if status != StatusCode::OK {
        bail!("the items feed answered {status}");
    }
    if media_type(&answer.response).as_deref() != Some("text/event-stream") {
        bail!("the items feed is not an event stream");
    }
    Ok(answer)
}

/// The app's icon, or `None` when it answers that it has none.
pub(crate) async fn read_icon(socket: &AppSocketPath) -> anyhow::Result<Option<AppIcon>> {
    let answer = get(socket, items_feed::ICON_PATH, "image/svg+xml, image/png").await?;
    let (status, format) = (answer.response.status(), media_type(&answer.response));
    match status {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND => return Ok(None),
        _ => bail!("the icon answered {status}"),
    }
    let format = match format.as_deref() {
        Some("image/png") => AppIconFormat::Png,
        Some("image/svg+xml") => AppIconFormat::Svg,
        _ => bail!("the icon is neither a PNG nor an SVG"),
    };
    let body = Limited::new(answer.response.into_body(), AppIcon::BYTES_MAX);
    let bytes = tokio::time::timeout(ICON_BODY_TIMEOUT, body.collect())
        .await
        .context("the icon's bytes took over 10 seconds")?
        .map_err(|error| anyhow::anyhow!("reading the icon failed: {error}"))?
        .to_bytes();
    Ok(Some(AppIcon::try_new(format, bytes.to_vec())?))
}

/// What an app answered when asked to show a link in its window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RevealAnswer {
    Revealed,
    /// The app has nothing at the link, or reveals no links.
    LinkNotFound,
    /// The app cannot show a window, such as without a display.
    WindowUnavailable,
}

/// Asks the app to show `link` in its own window, raising it with `activation_token` when given.
pub(crate) async fn reveal(
    socket: &AppSocketPath,
    link: &AppLink,
    activation_token: Option<&AppActivationToken>,
) -> Result<RevealAnswer, AppRequestError> {
    let request = Request::post(apps::REVEAL_PATH)
        .header(header::HOST, "localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .header(apps::APPS_VERSION_HEADER, apps::APPS_VERSION)
        .body(Full::new(Bytes::from(apps::encode_reveal_body(
            link,
            activation_token,
        ))))
        .map_err(anyhow::Error::from)?;
    let answer = send(socket, request, REVEAL_RESPONSE_TIMEOUT).await?;
    let status = answer.response.status();
    match status {
        _ if status.is_success() => Ok(RevealAnswer::Revealed),
        StatusCode::NOT_FOUND => Ok(RevealAnswer::LinkNotFound),
        StatusCode::SERVICE_UNAVAILABLE => Ok(RevealAnswer::WindowUnavailable),
        _ => Err(anyhow::anyhow!("the app answered the reveal with {status}").into()),
    }
}

fn media_type(response: &Response<Incoming>) -> Option<String> {
    let value = response
        .headers()
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?;
    let media_type = value.split(';').next()?.trim();
    Some(media_type.to_ascii_lowercase())
}
