//! The newest build of Mimux's Android app this server holds, and its APKs, which phones read
//! without a credential: Android installs an update only when its signature matches the installed
//! app's, and the build carries nothing private, as the phone's computer list is written apart.

use axum::{
    body::Body,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse as _, Response},
};
use mimux_application::android_app::{
    get_android_app_apk::{self, GetAndroidAppApk},
    get_android_app_release::{self, GetAndroidAppRelease},
};
use mimux_models::android_app::{AndroidAbi, AndroidVersionCode};
use mimux_wire::android_app::{APK_CONTENT_TYPE, android_app_release_to_json};

use crate::state::AppState;

const NO_RELEASE_MESSAGE: &str = "This server holds no build of the Android app.";
const NO_APK_MESSAGE: &str = "This server holds no such build of the Android app.";

pub(crate) async fn release(State(state): State<AppState>) -> Response {
    let Some(store) = &state.android_app_releases else {
        return text_response(StatusCode::NOT_FOUND, NO_RELEASE_MESSAGE);
    };
    let release = match get_android_app_release::execute(GetAndroidAppRelease, store).await {
        Ok(Some(release)) => release,
        Ok(None) => return text_response(StatusCode::NOT_FOUND, NO_RELEASE_MESSAGE),
        Err(error) => return failure(&error),
    };
    match android_app_release_to_json(&release) {
        Ok(json) => (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json,
        )
            .into_response(),
        Err(error) => failure(&error),
    }
}

pub(crate) async fn apk(
    State(state): State<AppState>,
    Path((version_code, abi)): Path<(String, String)>,
) -> Response {
    let request = version_code
        .parse()
        .ok()
        .and_then(|code| AndroidVersionCode::new(code).ok())
        .zip(abi.parse::<AndroidAbi>().ok())
        .map(|(version_code, abi)| GetAndroidAppApk { version_code, abi });
    let (Some(store), Some(request)) = (&state.android_app_releases, request) else {
        return text_response(StatusCode::NOT_FOUND, NO_APK_MESSAGE);
    };
    let apk = match get_android_app_apk::execute(request, store).await {
        Ok(Some(apk)) => apk,
        Ok(None) => return text_response(StatusCode::NOT_FOUND, NO_APK_MESSAGE),
        Err(error) => return failure(&error),
    };
    // A newer release published since the read deletes this one's files.
    let file = match tokio::fs::File::open(&apk.file).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return text_response(StatusCode::NOT_FOUND, NO_APK_MESSAGE);
        }
        Err(error) => return failure(&error),
    };
    (
        [
            (header::CONTENT_TYPE, APK_CONTENT_TYPE.to_owned()),
            (header::CONTENT_LENGTH, apk.size.bytes().to_string()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(file)),
    )
        .into_response()
}

fn text_response(status: StatusCode, message: &'static str) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        message,
    )
        .into_response()
}

fn failure(error: &dyn std::error::Error) -> Response {
    tracing::warn!(%error, "cannot serve the Android app's build");
    text_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        "This server cannot read its build of the Android app.",
    )
}
