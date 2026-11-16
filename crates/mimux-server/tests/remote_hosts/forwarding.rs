//! File, terminal path, and upload requests for a host, forwarded to its Mimux.

use mimux_wire::pb::{self, terminal_session_service_client::TerminalSessionServiceClient};
use prost::Message as _;

use super::{RemoteFixture, remote_fixture};

/// Answers the fixture's next forwarded `method` request with `reply`.
fn reply_to_forwarded(
    fixture: &RemoteFixture,
    method: &str,
    reply: Result<Vec<u8>, &tonic::Status>,
) {
    let tools = fixture.sessions.parent().unwrap();
    std::fs::write(
        tools.join(format!("reply-{method}")),
        mimux_wire::host_forward::encode_host_forward_reply(reply),
    )
    .unwrap();
}

/// The last `method` request the fixture's host received.
fn forwarded<Request: prost::Message + Default>(fixture: &RemoteFixture, method: &str) -> Request {
    let tools = fixture.sessions.parent().unwrap();
    let encoded = std::fs::read(tools.join(format!("forwarded-{method}"))).unwrap();
    Request::decode(encoded.as_slice()).unwrap()
}

#[tokio::test]
async fn file_requests_for_a_host_reach_its_mimux_without_naming_it() {
    let fixture = remote_fixture(&[]).await;
    let file = pb::ReadFileResponse {
        content_type: "text/markdown".to_owned(),
        data: b"# Notes".to_vec(),
        syntax_highlight: None,
        // A host whose Mimux predates preview reads answers without the newer fields.
        ..pb::ReadFileResponse::default()
    };
    reply_to_forwarded(&fixture, "read-file", Ok(file.encode_to_vec()));
    let preview = pb::ReadFilePreviewBounds {
        text_bytes_max: 1024,
        image_edge_pixels_max: 2048,
    };
    let mut files = pb::file_service_client::FileServiceClient::new(fixture.channel.clone());
    let read = files
        .read_file(pb::ReadFileRequest {
            path: "/srv/notes.md".to_owned(),
            host: Some("notebook".to_owned()),
            preview: Some(preview),
            version_known: Some("1a.0-7".to_owned()),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(read, file);
    assert_eq!(
        forwarded::<pb::ReadFileRequest>(&fixture, "read-file"),
        pb::ReadFileRequest {
            path: "/srv/notes.md".to_owned(),
            host: None,
            preview: Some(preview),
            version_known: Some("1a.0-7".to_owned()),
        }
    );

    let detail = pb::ErrorDetail {
        reason: pb::ErrorReason::QuickReadDisabled.into(),
        ..pb::ErrorDetail::default()
    };
    let refusal = tonic::Status::with_details(
        tonic::Code::FailedPrecondition,
        "the session's project disables quick-read",
        detail.encode_to_vec().into(),
    );
    reply_to_forwarded(&fixture, "list-directory", Err(&refusal));
    let directory = pb::TerminalSessionDirectory {
        session_name: "alpha".to_owned(),
        host: Some("notebook".to_owned()),
        path: "/srv/alpha".to_owned(),
    };
    let target = |directory| {
        Some(pb::list_directory_request::Target::TerminalSession(
            directory,
        ))
    };
    let refused = files
        .list_directory(pb::ListDirectoryRequest {
            target: target(directory.clone()),
            ..pb::ListDirectoryRequest::default()
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition);
    assert_eq!(refused.message(), refusal.message());
    assert_eq!(refused.details(), refusal.details());
    assert_eq!(
        forwarded::<pb::ListDirectoryRequest>(&fixture, "list-directory").target,
        target(pb::TerminalSessionDirectory {
            host: None,
            ..directory
        })
    );
}

#[tokio::test]
async fn terminal_paths_on_a_host_resolve_through_its_mimux() {
    let fixture = remote_fixture(&[]).await;
    let resolved = pb::ResolveTerminalPathResponse {
        path: Some(pb::TerminalPath {
            path: "/srv/alpha/notes.md".to_owned(),
            kind: pb::TerminalPathKind::File.into(),
            column_start: 0,
            column_end: 8,
        }),
    };
    reply_to_forwarded(
        &fixture,
        "resolve-terminal-path",
        Ok(resolved.encode_to_vec()),
    );
    let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
    let request = pb::ResolveTerminalPathRequest {
        session_name: "alpha".to_owned(),
        host: Some("notebook".to_owned()),
        row_cells: "notes.md".chars().map(String::from).collect(),
        column: 2,
        row: 0,
    };
    assert_eq!(
        terminal
            .resolve_terminal_path(request.clone())
            .await
            .unwrap()
            .into_inner(),
        resolved
    );
    assert_eq!(
        forwarded::<pb::ResolveTerminalPathRequest>(&fixture, "resolve-terminal-path"),
        pb::ResolveTerminalPathRequest {
            host: None,
            ..request.clone()
        }
    );
    let unknown = terminal
        .resolve_terminal_path(pb::ResolveTerminalPathRequest {
            host: Some("elsewhere".to_owned()),
            ..request
        })
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), tonic::Code::InvalidArgument);
}

#[tokio::test]
async fn project_uploads_reach_a_configured_hosts_mimux_and_return_its_path() {
    use mimux_wire::pb::{UploadProjectFileRequest, file_service_client::FileServiceClient};

    let fixture = remote_fixture(&[]).await;
    let mut files = FileServiceClient::new(fixture.channel.clone());
    let upload = |host: &str| UploadProjectFileRequest {
        project_id: "ALP".to_owned(),
        directory_path: None,
        file_name: "diagram.png".to_owned(),
        data: b"invented image bytes".to_vec(),
        host: Some(host.to_owned()),
    };
    let uploaded = files
        .upload_project_file(upload("notebook"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(uploaded.path, "/srv/ALP/.mimux/uploaded/diagram.png");
    let ssh = fixture.sessions.with_file_name("ssh");
    assert_eq!(
        std::fs::read(ssh.with_file_name("uploaded")).unwrap(),
        b"invented image bytes"
    );

    let unknown = files.upload_project_file(upload("rig")).await.unwrap_err();
    assert_eq!(unknown.code(), tonic::Code::InvalidArgument);
    let confirmed = files
        .upload_project_file(UploadProjectFileRequest {
            directory_path: Some("/srv/ALP/.mimux/uploaded".to_owned()),
            ..upload("notebook")
        })
        .await
        .unwrap_err();
    assert_eq!(confirmed.code(), tonic::Code::InvalidArgument);

    for (body, code, message) in [
        (
            "printf 'error: unrecognized subcommand %s\\n' \"'upload'\" >&2\nexit 2",
            tonic::Code::FailedPrecondition,
            "the Mimux on notebook predates uploads from standard input; update it there: \
             error: unrecognized subcommand 'upload'",
        ),
        (
            "echo 'mimux: project is paused' >&2\nexit 4",
            tonic::Code::FailedPrecondition,
            "the Mimux on notebook refused the upload: project is paused",
        ),
        (
            "echo 'mimux: project was not found' >&2\nexit 6",
            tonic::Code::NotFound,
            "the Mimux on notebook refused the upload: project was not found",
        ),
        (
            "echo 'Connection refused' >&2\nexit 255",
            tonic::Code::Unavailable,
            "cannot reach notebook: Connection refused",
        ),
    ] {
        std::fs::write(&ssh, format!("#!/bin/sh\n{body}\n")).unwrap();
        let error = files
            .upload_project_file(upload("notebook"))
            .await
            .unwrap_err();
        assert_eq!((error.code(), error.message()), (code, message), "{body}");
    }
}
