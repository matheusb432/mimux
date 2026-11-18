//! Reveals that ask an app to show a link, and why it could not.

use std::path::Path;

use axum::{
    extract::{Request, State},
    http::{StatusCode, header},
};
use mimux_wire::pb::{self, ErrorReason, app_service_client::AppServiceClient};

use super::{ConfiguredApp, Received, Requests, reason, spawn, write_config};
use crate::support;

/// An app that answers every reveal with `status` and records each request.
fn serve_reveals(socket: &Path, status: StatusCode) -> (Requests, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    let requests = Requests::default();
    let router = axum::Router::new()
        .route(
            "/mimux/v1/reveal",
            axum::routing::post(
                move |State(requests): State<Requests>, request: Request| async move {
                    let (parts, body) = request.into_parts();
                    let body = axum::body::to_bytes(body, 64 * 1024).await.unwrap();
                    requests.0.lock().unwrap().push(Received {
                        method: parts.method.to_string(),
                        target: parts.uri.to_string(),
                        headers: parts.headers,
                        body: body.to_vec(),
                    });
                    status
                },
            ),
        )
        .with_state(requests.clone());
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (requests, task)
}

#[tokio::test]
async fn reveals_ask_the_app_to_show_the_link_and_say_why_it_could_not() {
    let workspace = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir().unwrap();
    let [shows, gone, headless, stopped] = ["shows", "gone", "headless", "stopped"]
        .map(|id| sockets.path().join(format!("{id}.sock")));
    let (requests, _shows) = serve_reveals(&shows, StatusCode::NO_CONTENT);
    let (_, _gone) = serve_reveals(&gone, StatusCode::NOT_FOUND);
    let (_, _headless) = serve_reveals(&headless, StatusCode::SERVICE_UNAVAILABLE);
    let starts = sockets.path().join("starts");
    let touch = format!("touch '{}'", starts.display());
    let config = write_config(
        workspace.path(),
        &[
            ConfiguredApp {
                id: "shows",
                socket: &shows,
                start: &[],
            },
            ConfiguredApp {
                id: "gone",
                socket: &gone,
                start: &[],
            },
            ConfiguredApp {
                id: "headless",
                socket: &headless,
                start: &[],
            },
            ConfiguredApp {
                id: "stopped",
                socket: &stopped,
                start: &["/bin/sh", "-c", &touch],
            },
        ],
    );
    let server = spawn(workspace.path(), &config);
    let mut apps = AppServiceClient::new(support::connect(server.port()).await);
    let reveal = |app_id: &str, link: &str| pb::RevealAppRequest {
        app_id: app_id.to_owned(),
        link: link.to_owned(),
        activation_token: None,
    };

    apps.reveal_app(reveal("shows", "rounds/birdsong/2@gus/"))
        .await
        .unwrap();
    let received = requests.last();
    assert_eq!(
        (received.method.as_str(), received.target.as_str()),
        ("POST", "/mimux/v1/reveal")
    );
    assert_eq!(received.headers[header::HOST], "localhost");
    assert_eq!(received.headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(received.headers["mimux-apps-version"], "1");
    let body: serde_json::Value = serde_json::from_slice(&received.body).unwrap();
    assert_eq!(body, serde_json::json!({"link": "rounds/birdsong/2@gus/"}));

    let failures = [
        (
            "gone",
            "rounds/x/1/",
            tonic::Code::NotFound,
            ErrorReason::AppLinkNotFound,
        ),
        (
            "headless",
            "",
            tonic::Code::Unavailable,
            ErrorReason::AppWindowUnavailable,
        ),
        (
            "stopped",
            "",
            tonic::Code::Unavailable,
            ErrorReason::AppStopped,
        ),
        (
            "missing",
            "",
            tonic::Code::NotFound,
            ErrorReason::AppNotFound,
        ),
    ];
    for (app_id, link, code, expected) in failures {
        let error = apps.reveal_app(reveal(app_id, link)).await.unwrap_err();
        assert_eq!((error.code(), reason(&error)), (code, expected), "{app_id}");
    }
    let error = apps
        .reveal_app(reveal("shows", "../escape"))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    assert_eq!(requests.all().len(), 1, "an invalid link reaches no app");
    assert!(
        !stopped.exists() && !starts.exists(),
        "revealing never starts an app"
    );
}

#[tokio::test]
async fn reveals_carry_the_clicks_activation_token_and_refuse_an_invalid_one() {
    let workspace = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("shows.sock");
    let (requests, _shows) = serve_reveals(&socket, StatusCode::NO_CONTENT);
    let config = write_config(
        workspace.path(),
        &[ConfiguredApp {
            id: "shows",
            socket: &socket,
            start: &[],
        }],
    );
    let server = spawn(workspace.path(), &config);
    let mut apps = AppServiceClient::new(support::connect(server.port()).await);
    let reveal = |token: &str| pb::RevealAppRequest {
        app_id: "shows".to_owned(),
        link: "rounds/birdsong/2/".to_owned(),
        activation_token: Some(token.to_owned()),
    };

    apps.reveal_app(reveal("mutter/1")).await.unwrap();
    let error = apps.reveal_app(reveal("two words")).await.unwrap_err();

    let body: serde_json::Value = serde_json::from_slice(&requests.last().body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"link": "rounds/birdsong/2/", "activation_token": "mutter/1"})
    );
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    assert_eq!(requests.all().len(), 1, "an invalid token reaches no app");
}
