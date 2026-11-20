//! Serves unchanged files in an opaque-origin document, including on direct navigation.

use axum::{
    Extension,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
};
use mimux_application::files::{
    open_file_preview,
    read_file::{self, ReadFile},
    read_file_preview,
};
use mimux_models::{
    connections::{ConnectionCredential, ConnectionOrigin},
    files::FilePreviewPath,
};
use mimux_wire::file_preview::{self, FilePreviewRequest};

use crate::{
    connections::{
        ConnectionAccess, ConnectionRequestOrigin, ConnectionSecurity,
        file_previews::FilePreviewAccess,
    },
    file_operations::FileOperationError,
    state::AppState,
};

mod byte_range;

const VIEWER_HTML: &str = include_str!("file_preview/viewer.html");
const VIEWER_CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; frame-src 'self'; frame-ancestors 'self'; base-uri 'none'";

pub(super) async fn mount(
    State(state): State<AppState>,
    Extension(security): Extension<ConnectionSecurity>,
    Extension(access): Extension<ConnectionAccess>,
    origin: Option<Extension<ConnectionRequestOrigin>>,
    query: Result<Query<FilePreviewRequest>, QueryRejection>,
) -> Response {
    let Ok(Query(query)) = query else {
        return error_response(StatusCode::BAD_REQUEST, "A file path is required.");
    };
    let result = state
        .file_operations
        .run(move || async move {
            open_file_preview::execute(
                ReadFile::whole(
                    mimux_models::files::AbsoluteFilePath::try_new(query.path)
                        .map_err(read_file::Error::from)?,
                ),
                &state.file_system,
            )
        })
        .await;
    let scope = match result {
        Ok(Ok(scope)) => scope,
        Ok(Err(open_file_preview::Error::Read(error))) => return read_error(&error),
        Ok(Err(open_file_preview::Error::UnsupportedPath)) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "This file path cannot be previewed.",
            );
        }
        Err(error) => return operation_error(error),
    };
    let origin = origin.map_or_else(
        || ConnectionRequestOrigin::served_here(&security.local_origin),
        |origin| origin.0,
    );
    match security.issue_file_preview(scope, &origin, access).await {
        Ok(url) => private_headers(url.into_response()),
        Err(error) => {
            tracing::error!(%error, "file preview authorization failed");
            error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The preview could not be opened.",
            )
        }
    }
}

pub(super) async fn read_mounted(
    State(state): State<AppState>,
    Extension(access): Extension<FilePreviewAccess>,
    Extension(credential): Extension<ConnectionCredential>,
    Path((_, path)): Path<(String, String)>,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let Ok(path) = FilePreviewPath::parse(path) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "The link is outside this preview's directory.",
        );
    };
    if headers
        .get(file_preview::DESTINATION_HEADER)
        .or_else(|| headers.get("sec-fetch-dest"))
        .is_some_and(|destination| destination == "document")
    {
        let source = uri.to_string();
        let original = file_preview::mounted_url(&credential, access.scope.initial_path());
        return viewer_response(StatusCode::OK, &source, &original, "");
    }
    let embedding_page = access.embedding_page.clone();
    let result = state
        .file_operations
        .run(move || async move {
            read_file_preview::execute(
                &read_file_preview::ReadFilePreview {
                    scope: access.scope,
                    path,
                },
                &state.file_system,
            )
        })
        .await;
    let mut response = match result {
        Ok(Ok(file)) => isolated(
            byte_range::response(file, &headers, &method),
            embedding_page.as_ref(),
        ),
        Ok(Err(read_file_preview::Error::Read(error))) => read_error(&error),
        Ok(Err(read_file_preview::Error::OutsideDirectory)) => error_response(
            StatusCode::FORBIDDEN,
            "The link is outside this preview's directory.",
        ),
        Ok(Err(read_file_preview::Error::UnsupportedPath)) => error_response(
            StatusCode::BAD_REQUEST,
            "This file path cannot be previewed.",
        ),
        Err(error) => operation_error(error),
    };
    // The grant authorizes this directory; opaque preview scripts carry no cookies.
    if headers
        .get(header::ORIGIN)
        .is_some_and(|origin| origin == "null")
    {
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("null"),
        );
    }
    response
}

pub(super) async fn read(
    State(state): State<AppState>,
    query: Result<Query<FilePreviewRequest>, QueryRejection>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let Ok(Query(query)) = query else {
        return error_response(StatusCode::BAD_REQUEST, "A file path is required.");
    };
    let result = state
        .file_operations
        .run(move || async move {
            read_file::execute(
                ReadFile::whole(
                    mimux_models::files::AbsoluteFilePath::try_new(query.path)
                        .map_err(read_file::Error::from)?,
                ),
                &state.file_system,
            )
        })
        .await;
    match result {
        Ok(Ok(read)) => match read.into_whole() {
            Some(file) => isolated(byte_range::response(file, &headers, &method), None),
            None => error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The file could not be read.",
            ),
        },
        Ok(Err(error)) => read_error(&error),
        Err(error) => operation_error(error),
    }
}

fn operation_error(error: FileOperationError) -> Response {
    match error {
        FileOperationError::Overloaded => error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many file operations. Retry shortly.",
        ),
        FileOperationError::Join(error) => {
            tracing::error!(%error, "file preview operation failed");
            error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The file could not be read.",
            )
        }
    }
}

fn read_error(error: &read_file::Error) -> Response {
    use read_file::Error;
    match error {
        Error::MissingPath | Error::PathMustBeAbsolute { .. } => error_response(
            StatusCode::BAD_REQUEST,
            "An absolute file path is required.",
        ),
        Error::NotFile { .. } => error_response(StatusCode::BAD_REQUEST, "The path is not a file."),
        Error::NotFound { .. } => error_response(StatusCode::NOT_FOUND, "The file was not found."),
        Error::PermissionDenied { .. } => {
            error_response(StatusCode::FORBIDDEN, "Access to the file was denied.")
        }
        Error::TooLarge { .. } => error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The file exceeds the preview size limit.",
        ),
        Error::Unexpected { .. } => {
            tracing::error!(%error, path = error.path(), "file preview read failed");
            error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The file could not be read.",
            )
        }
    }
}

pub(crate) fn error_response(status: StatusCode, message: &str) -> Response {
    viewer_response(status, "", "", message)
}

fn viewer_response(status: StatusCode, source: &str, original: &str, message: &str) -> Response {
    let body = if source.is_empty() {
        format!(
            "<main role=\"alert\"><p>{}</p><p>Close this preview or restore the original file to continue.</p></main>",
            escape_html(message)
        )
    } else {
        format!(
            "<iframe title=\"Rendered HTML preview\" src=\"{}\" sandbox=\"{}\" referrerpolicy=\"no-referrer\" allow=\"{}\"></iframe>",
            escape_html(source),
            file_preview::SANDBOX_TOKENS,
            file_preview::FRAME_PERMISSIONS
        )
    };
    let restore = if original.is_empty() {
        String::new()
    } else {
        format!("<a href=\"{}\">Restore original</a>", escape_html(original))
    };
    viewer_page(status, "File preview", &restore, &body)
}

/// Mimux's page around a sandboxed frame or a readable error, with a Return to Mimux control
/// and `navigation` beside it; `title` and the HTML fragments must already be escaped.
pub(crate) fn viewer_page(
    status: StatusCode,
    title: &str,
    navigation: &str,
    body: &str,
) -> Response {
    let html = VIEWER_HTML
        .replace("{{title}}", title)
        .replace("{{restore}}", navigation)
        .replace("{{body}}", body);
    let mut response = private_headers((status, Html(html)).into_response());
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(VIEWER_CONTENT_SECURITY_POLICY),
    );
    response.headers_mut().insert(
        header::VARY,
        HeaderValue::from_static("Sec-Fetch-Dest, x-mimux-preview-destination"),
    );
    response
}

pub(crate) fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn isolated(mut response: Response, embedding_page: Option<&ConnectionOrigin>) -> Response {
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        sandbox_policy(embedding_page),
    );
    private_headers(response)
}

/// The sandbox policy of a frame's response, which `embedding_page` may embed beside this
/// server's own pages.
pub(crate) fn sandbox_policy(embedding_page: Option<&ConnectionOrigin>) -> HeaderValue {
    embedding_page
        .and_then(|page| {
            HeaderValue::try_from(file_preview::content_security_policy_embedded_by(page)).ok()
        })
        .unwrap_or(HeaderValue::from_static(
            file_preview::CONTENT_SECURITY_POLICY,
        ))
}

pub(crate) fn private_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}
