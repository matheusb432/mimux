//! Proxies a granted frame's requests to its local app's Unix socket over HTTP/1.1, keeping the
//! frame's opaque origin, the app's headers and mimux's credentials apart.

use std::{error::Error as _, time::Duration};

use axum::{
    Extension, Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse as _, Response},
    routing::any,
};
use futures_util::StreamExt as _;
use http_body_util::{BodyStream, LengthLimitError, Limited};
use hyper_util::rt::TokioIo;
use mimux_application::ports::AppSocketError;
use mimux_models::{apps::LocalApp, connections::ConnectionOrigin};
use mimux_wire::{apps, file_preview};
use tokio::sync::OwnedSemaphorePermit;

use crate::{
    connections::app_grants::AppGrantAccess,
    http::file_preview::{escape_html, private_headers, sandbox_policy, viewer_page},
    state::AppState,
};

/// Requests in flight to one app, open streams included, beyond which mimux answers `503`.
pub(crate) const APP_REQUESTS_IN_FLIGHT_MAX: usize = 32;
const REQUEST_BODY_BYTES_MAX: usize = 1024 * 1024;
const RESPONSE_HEADERS_TIMEOUT: Duration = Duration::from_secs(30);
const RETRY_AFTER_SECONDS: HeaderValue = HeaderValue::from_static("5");
const FORWARDED_METHODS: &str = "GET, HEAD, POST, PATCH, DELETE";
pub(crate) const GRANT_GONE_MESSAGE: &str =
    "This app page has expired or is unavailable. Open the app again from Mimux.";
/// Mimux calls the app here itself, so frames never reach it.
const RESERVED_SEGMENT: &str = "mimux";

const FORWARDED_REQUEST_HEADERS: [HeaderName; 14] = [
    header::ACCEPT,
    header::ACCEPT_ENCODING,
    header::ACCEPT_LANGUAGE,
    header::CACHE_CONTROL,
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::IF_MATCH,
    header::IF_MODIFIED_SINCE,
    header::IF_NONE_MATCH,
    header::IF_RANGE,
    HeaderName::from_static("last-event-id"),
    header::PRAGMA,
    header::RANGE,
    header::USER_AGENT,
];

const FORWARDED_RESPONSE_HEADERS: [HeaderName; 16] = [
    header::ACCEPT_RANGES,
    header::ACCESS_CONTROL_EXPOSE_HEADERS,
    header::CACHE_CONTROL,
    header::CONTENT_DISPOSITION,
    header::CONTENT_ENCODING,
    header::CONTENT_LANGUAGE,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::CONTENT_SECURITY_POLICY,
    header::CONTENT_TYPE,
    header::ETAG,
    header::EXPIRES,
    header::LAST_MODIFIED,
    header::LOCATION,
    header::RETRY_AFTER,
    header::VARY,
];

/// The response headers an opaque frame's scripts read beyond the CORS-safelisted ones, besides
/// any the app exposes.
const OPAQUE_FRAME_EXPOSED_HEADERS: [&str; 4] =
    ["Accept-Ranges", "Content-Range", "ETag", "Retry-After"];

/// Routes every request under a grant to the proxy; [`crate::connections::protect`] has
/// authorized the grant and answered preflights before it runs.
pub(crate) fn router(state: AppState) -> Router {
    Router::new()
        .route(apps::MOUNT_ROOT_ROUTE, any(proxy))
        .route(apps::MOUNT_ROUTE, any(proxy))
        .with_state(state)
}

/// Mimux answers an app frame's preflight itself, never forwarding it.
pub(crate) fn preflight_response() -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("null"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static(FORWARDED_METHODS),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("content-type, range, if-range, if-none-match, last-event-id"),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    response
}

/// Mimux's own answer to a frame request: a readable page for navigations and plain text
/// otherwise, which an opaque frame's scripts may read.
pub(crate) fn error_response(status: StatusCode, message: &str, request: &HeaderMap) -> Response {
    let mut response = if is_navigation(request) {
        viewer_page(
            status,
            "App",
            "",
            &format!(
                "<main role=\"alert\"><p>{}</p></main>",
                escape_html(message)
            ),
        )
    } else {
        private_headers(
            (
                status,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                message.to_owned(),
            )
                .into_response(),
        )
    };
    if matches!(
        status,
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS
    ) {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, RETRY_AFTER_SECONDS);
    }
    allow_opaque_origin(request, response.headers_mut());
    response
}

async fn proxy(
    State(state): State<AppState>,
    Extension(grant): Extension<AppGrantAccess>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let reply = |status: StatusCode, message: &str| error_response(status, message, &headers);
    if !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::POST | Method::PATCH | Method::DELETE
    ) {
        let mut response = reply(
            StatusCode::METHOD_NOT_ALLOWED,
            "Apps take only GET, HEAD, POST, PATCH and DELETE.",
        );
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static(FORWARDED_METHODS));
        return response;
    }
    let Some(target) = app_target(request.uri()).filter(|target| !is_reserved(target)) else {
        return reply(StatusCode::NOT_FOUND, "This app page does not exist.");
    };
    let Some(app) = state.apps.get(&grant.app) else {
        return reply(StatusCode::GONE, "This app is no longer configured.");
    };
    if is_document_destination(&headers) {
        let frame = format!(
            "<iframe title=\"{}\" src=\"{}\" sandbox=\"{}\" referrerpolicy=\"no-referrer\" allow=\"{}\"></iframe>",
            escape_html(app.name.as_ref()),
            escape_html(&request.uri().to_string()),
            file_preview::SANDBOX_TOKENS,
            file_preview::FRAME_PERMISSIONS
        );
        return viewer_page(StatusCode::OK, &escape_html(app.name.as_ref()), "", &frame);
    }
    let Some(permit) = state
        .app_admissions
        .get(&app.id)
        .and_then(|admission| admission.clone().try_acquire_owned().ok())
    else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            "The app is answering too many requests. Retry shortly.",
        );
    };
    if declared_length(&headers).is_some_and(|length| length > REQUEST_BODY_BYTES_MAX as u64) {
        return reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The request body is larger than apps accept.",
        );
    }
    forward(app, grant, request, &target, permit)
        .await
        .unwrap_or_else(|(status, message)| reply(status, message))
}

/// Sends the request to the app on a connection of its own and streams the answer back, until
/// the app ends it, the client leaves, or the grant's connection is cancelled.
async fn forward(
    app: &LocalApp,
    grant: AppGrantAccess,
    request: Request,
    target: &str,
    permit: OwnedSemaphorePermit,
) -> Result<Response, (StatusCode, &'static str)> {
    let stream = mimux_infra::apps::connect(&app.socket)
        .await
        .map_err(|error| {
            if !error.is_stopped() {
                tracing::warn!(app = %app.id, %error, "app socket refused a frame request");
            }
            let message = match error {
                AppSocketError::Missing | AppSocketError::Refused => {
                    "The app is not running. Open it again from Mimux to start it."
                }
                AppSocketError::ForeignPeer { .. } | AppSocketError::Unreachable(_) => {
                    "The app cannot be reached."
                }
            };
            (StatusCode::SERVICE_UNAVAILABLE, message)
        })?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|error| {
            tracing::warn!(app = %app.id, %error, "app connection failed");
            (StatusCode::BAD_GATEWAY, "The app's connection failed.")
        })?;
    let connection = AbortOnDrop(tokio::spawn(async move {
        if let Err(error) = connection.await {
            tracing::debug!(%error, "app connection ended");
        }
    }));
    let request_headers = request.headers().clone();
    let upstream = upstream_request(&grant, request, target).map_err(|error| {
        tracing::warn!(app = %app.id, %error, "building the app request failed");
        (StatusCode::BAD_REQUEST, "The request cannot reach the app.")
    })?;
    let (cancellation, embedding_page) = (grant.connection.cancellation, grant.embedding_page);
    let answered = tokio::select! {
        answered = tokio::time::timeout(RESPONSE_HEADERS_TIMEOUT, sender.send_request(upstream)) => {
            answered
        }
        () = cancellation.cancelled() => return Err((StatusCode::GONE, GRANT_GONE_MESSAGE)),
    };
    let response = answered
        .map_err(|_| {
            (
                StatusCode::GATEWAY_TIMEOUT,
                "The app did not answer within 30 seconds.",
            )
        })?
        .map_err(|error| {
            if is_body_too_large(&error) {
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "The request body is larger than apps accept.",
                );
            }
            tracing::warn!(app = %app.id, %error, "the app sent no response");
            (
                StatusCode::BAD_GATEWAY,
                "The app closed the connection without answering.",
            )
        })?;
    let (parts, body) = response.into_parts();
    let mut headers = HeaderMap::new();
    for name in &FORWARDED_RESPONSE_HEADERS {
        for value in parts.headers.get_all(name) {
            headers.append(name.clone(), value.clone());
        }
    }
    if headers
        .get_all(header::LOCATION)
        .iter()
        .any(|location| !is_relative_path_reference(location.as_bytes()))
    {
        tracing::warn!(app = %app.id, "the app redirected outside its relative paths");
        return Err((
            StatusCode::BAD_GATEWAY,
            "The app redirected to an address outside itself.",
        ));
    }
    isolate(embedding_page.as_ref(), &request_headers, &mut headers);
    let guard = (permit, connection);
    let body = BodyStream::new(body)
        .filter_map(|frame| async move {
            match frame {
                Ok(frame) => frame.into_data().ok().map(Ok),
                Err(error) => Some(Err(error)),
            }
        })
        .take_until(async move { cancellation.cancelled().await })
        .map(move |chunk| {
            let _ = &guard;
            chunk
        });
    let mut response = Response::new(Body::from_stream(body));
    *response.status_mut() = parts.status;
    *response.headers_mut() = headers;
    Ok(response)
}

/// The path and query after the grant, exactly as received, which the app sees as its own.
fn app_target(uri: &axum::http::Uri) -> Option<String> {
    let rest = uri.path().strip_prefix(apps::MOUNT_PREFIX)?;
    let path = &rest[rest.find('/')?..];
    Some(match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    })
}

/// Whether the target's first segment, decoded, is mimux's reserved one.
fn is_reserved(target: &str) -> bool {
    let path = target.split('?').next().unwrap_or_default();
    path.split('/')
        .find(|segment| !matches!(*segment, "" | "."))
        .is_some_and(|segment| percent_decoded(segment).eq_ignore_ascii_case(RESERVED_SEGMENT))
}

fn percent_decoded(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(byte) = escaped {
            decoded.push(byte);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn upstream_request(
    grant: &AppGrantAccess,
    request: Request,
    target: &str,
) -> Result<hyper::Request<Limited<Body>>, axum::http::Error> {
    let (parts, body) = request.into_parts();
    let mut upstream = hyper::Request::builder()
        .method(parts.method)
        .uri(target)
        .header(header::HOST, "localhost")
        .header(apps::APPS_VERSION_HEADER, apps::APPS_VERSION);
    for name in &FORWARDED_REQUEST_HEADERS {
        for value in parts.headers.get_all(name) {
            upstream = upstream.header(name, value);
        }
    }
    if let Some(path) = &grant.project_path {
        upstream = upstream.header(apps::PROJECT_PATH_HEADER, apps::encode_project_path(path));
    }
    upstream.body(Limited::new(body, REQUEST_BODY_BYTES_MAX))
}

fn declared_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

fn is_body_too_large(error: &hyper::Error) -> bool {
    let mut source = error.source();
    while let Some(cause) = source {
        if cause.is::<LengthLimitError>() {
            return true;
        }
        source = cause.source();
    }
    false
}

/// A relative-path reference: no scheme, no authority and no leading `/`, in printable ASCII.
fn is_relative_path_reference(location: &[u8]) -> bool {
    let first_segment = location
        .split(|byte| matches!(byte, b'/' | b'?' | b'#'))
        .next()
        .unwrap_or_default();
    location
        .iter()
        .all(|byte| byte.is_ascii_graphic() && *byte != b'\\')
        && location.first() != Some(&b'/')
        && !first_segment.contains(&b':')
}

/// Adds the headers that keep a response inside its opaque frame, which only this server's pages
/// and `embedding_page` may embed.
fn isolate(
    embedding_page: Option<&ConnectionOrigin>,
    request: &HeaderMap,
    response: &mut HeaderMap,
) {
    response.append(
        header::CONTENT_SECURITY_POLICY,
        sandbox_policy(embedding_page),
    );
    response.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if !response.contains_key(header::CACHE_CONTROL) {
        response.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    allow_opaque_origin(request, response);
}

/// Lets the frame's scripts, whose origin is opaque, read the response and the headers they need
/// for ranges, revalidation and retries, and keeps caches from answering a request with a
/// response stored for another `Origin`.
fn allow_opaque_origin(request: &HeaderMap, response: &mut HeaderMap) {
    let varies_by_origin = response.get_all(header::VARY).iter().any(|vary| {
        vary.to_str().is_ok_and(|vary| {
            vary.split(',')
                .map(str::trim)
                .any(|name| name == "*" || name.eq_ignore_ascii_case("origin"))
        })
    });
    if !varies_by_origin {
        response.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    let is_opaque = request
        .get(header::ORIGIN)
        .is_some_and(|origin| origin == "null");
    if !is_opaque {
        return;
    }
    response.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("null"),
    );
    let exposed: Vec<String> = response
        .get_all(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|name| name.trim().to_owned())
        .collect();
    let missing: Vec<&str> = OPAQUE_FRAME_EXPOSED_HEADERS
        .into_iter()
        .filter(|name| {
            !exposed
                .iter()
                .any(|exposed| exposed.eq_ignore_ascii_case(name))
        })
        .collect();
    if !missing.is_empty()
        && let Ok(value) = HeaderValue::from_str(&missing.join(", "))
    {
        response.append(header::ACCESS_CONTROL_EXPOSE_HEADERS, value);
    }
}

/// A frame link opened as a page, which the service worker reports when it forwards it.
fn is_document_destination(request: &HeaderMap) -> bool {
    request
        .get(file_preview::DESTINATION_HEADER)
        .or_else(|| request.get("sec-fetch-dest"))
        .is_some_and(|destination| destination == "document")
}

fn is_navigation(request: &HeaderMap) -> bool {
    match request
        .get(file_preview::DESTINATION_HEADER)
        .or_else(|| request.get("sec-fetch-dest"))
    {
        Some(destination) => matches!(destination.as_bytes(), b"document" | b"iframe" | b"frame"),
        None => request
            .get(header::ACCEPT)
            .and_then(|accept| accept.to_str().ok())
            .is_some_and(|accept| accept.contains("text/html")),
    }
}

/// Ends the app connection's task when the response that uses it is dropped.
pub(crate) struct AbortOnDrop(pub(crate) tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_keep_the_path_and_query_after_the_grant_as_received() {
        let target = |uri: &str| app_target(&uri.parse().unwrap());
        assert_eq!(target("/api/apps/g/").as_deref(), Some("/"));
        assert_eq!(
            target("/api/apps/g/rounds/caf%C3%A9/2/?view=a%20b&x").as_deref(),
            Some("/rounds/caf%C3%A9/2/?view=a%20b&x")
        );
        assert_eq!(target("/api/apps/g"), None);
    }

    #[test]
    fn requests_reach_the_app_with_only_allowed_headers_and_mimuxs_own() {
        let grant = |project_path: Option<&str>| AppGrantAccess {
            app: mimux_models::apps::AppId::try_new("app".to_owned()).unwrap(),
            project_path: project_path
                .map(|path| mimux_models::apps::AppPath::normalize(path).unwrap()),
            embedding_page: None,
            connection: crate::connections::ConnectionAccess {
                device: None,
                cancellation: crate::connections::ConnectionCancellation::default(),
            },
        };
        let request = || {
            let mut request = Request::new(Body::empty());
            for (name, value) in [
                ("accept", "text/html"),
                ("range", "bytes=0-9"),
                ("last-event-id", "4"),
                ("cookie", "mimux_session=secret"),
                ("authorization", "Bearer secret"),
                ("referer", "https://phone.example/api/apps/grant/"),
                ("origin", "null"),
                ("forwarded", "for=1.2.3.4"),
                ("x-forwarded-for", "1.2.3.4"),
                ("x-real-ip", "1.2.3.4"),
                ("tailscale-user-login", "ana@example.com"),
                ("sec-fetch-dest", "empty"),
                ("x-mimux-preview-destination", "iframe"),
                ("mimux-project-path", "/forged"),
                ("connection", "keep-alive"),
                ("host", "phone.example"),
            ] {
                request
                    .headers_mut()
                    .append(name, HeaderValue::from_static(value));
            }
            request
        };
        let upstream = upstream_request(&grant(Some("/home/ana/café")), request(), "/a?b").unwrap();
        assert_eq!(upstream.uri(), "/a?b");
        let mut names: Vec<_> = upstream.headers().keys().map(HeaderName::as_str).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "accept",
                "host",
                "last-event-id",
                "mimux-apps-version",
                "mimux-project-path",
                "range"
            ]
        );
        assert_eq!(upstream.headers()[header::HOST], "localhost");
        assert_eq!(upstream.headers()[apps::APPS_VERSION_HEADER], "1");
        assert_eq!(
            upstream.headers()[apps::PROJECT_PATH_HEADER],
            "/home/ana/caf%C3%A9"
        );
        let unscoped = upstream_request(&grant(None), request(), "/").unwrap();
        assert!(!unscoped.headers().contains_key(apps::PROJECT_PATH_HEADER));
    }

    #[test]
    fn the_reserved_root_segment_is_recognized_however_it_is_spelled() {
        for target in [
            "/mimux/v1/items",
            "/mimux",
            "//mimux/v1/icon",
            "/./%6Dimux/v1/items",
            "/MIMUX/",
        ] {
            assert!(is_reserved(target), "{target}");
        }
        for target in ["/", "/rounds/mimux/", "/mimuxes", "/?mimux"] {
            assert!(!is_reserved(target), "{target}");
        }
    }

    #[test]
    fn only_relative_path_locations_are_forwarded() {
        for location in ["2/", "rounds/a/", "../", "?page=2", ""] {
            assert!(
                is_relative_path_reference(location.as_bytes()),
                "{location}"
            );
        }
        for location in [
            "/rounds",
            "//evil.example/",
            "https://evil.example/",
            "javascript:alert(1)",
            "a\\b",
            "a b",
        ] {
            assert!(
                !is_relative_path_reference(location.as_bytes()),
                "{location}"
            );
        }
    }

    #[test]
    fn isolation_adds_the_sandbox_beside_the_apps_policy_and_opens_reads_to_opaque_frames() {
        let mut request = HeaderMap::new();
        request.insert(header::ORIGIN, HeaderValue::from_static("null"));
        let mut response = HeaderMap::new();
        response.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'self'"),
        );
        response.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("max-age=60"),
        );
        isolate(None, &request, &mut response);
        assert_eq!(
            response
                .get_all(header::CONTENT_SECURITY_POLICY)
                .iter()
                .collect::<Vec<_>>(),
            ["default-src 'self'", file_preview::CONTENT_SECURITY_POLICY]
        );
        assert_eq!(response[header::CACHE_CONTROL], "max-age=60");
        assert_eq!(response[header::ACCESS_CONTROL_ALLOW_ORIGIN], "null");
        assert_eq!(response[header::VARY], "Origin");
        assert_eq!(
            response[header::ACCESS_CONTROL_EXPOSE_HEADERS],
            "Accept-Ranges, Content-Range, ETag, Retry-After"
        );

        let mut response = HeaderMap::new();
        response.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("X-Round, etag"),
        );
        isolate(None, &request, &mut response);
        assert_eq!(
            response
                .get_all(header::ACCESS_CONTROL_EXPOSE_HEADERS)
                .iter()
                .collect::<Vec<_>>(),
            ["X-Round, etag", "Accept-Ranges, Content-Range, Retry-After"]
        );

        let mut response = HeaderMap::new();
        response.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        isolate(None, &HeaderMap::new(), &mut response);
        assert_eq!(
            response.get_all(header::VARY).iter().collect::<Vec<_>>(),
            ["Accept-Encoding", "Origin"]
        );
        assert_eq!(response[header::CACHE_CONTROL], "no-store");
        assert!(!response.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        assert!(!response.contains_key(header::ACCESS_CONTROL_EXPOSE_HEADERS));
    }

    #[test]
    fn mimux_overload_answers_let_opaque_frames_read_when_to_retry() {
        let mut request = HeaderMap::new();
        request.insert(header::ORIGIN, HeaderValue::from_static("null"));
        let response = error_response(StatusCode::SERVICE_UNAVAILABLE, "Busy.", &request);
        let headers = response.headers();
        assert!(headers.contains_key(header::RETRY_AFTER));
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "null");
        assert_eq!(headers[header::VARY], "Origin");
        assert!(
            headers[header::ACCESS_CONTROL_EXPOSE_HEADERS]
                .to_str()
                .unwrap()
                .contains("Retry-After")
        );
    }
}
