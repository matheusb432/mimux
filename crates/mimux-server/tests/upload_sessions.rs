#![cfg(test)]

//! Drives resumable uploads through the real process: chunks, interrupted bodies, commits, and
//! sessions that end with the server.

use std::{
    io::Write as _,
    net::TcpStream,
    path::{Path, PathBuf},
    process::Child,
    time::Duration,
};

use mimux_wire::pb::{
    AppendUploadChunkRequest, CommitUploadSessionRequest, CreateUploadSessionRequest,
    DeleteUploadSessionRequest, ErrorDetail, ErrorReason, GetUploadSessionRequest,
    UploadSessionProjectDestination, create_upload_session_request,
    file_service_client::FileServiceClient, project_service_client::ProjectServiceClient,
};
use prost::Message as _;
use support::Channel;
use tonic::{Code, Status};

use crate::support;

const CHUNK_BYTES: usize = 1024 * 1024;

fn spawn_hermetic_server(port: u16, home: &Path, workspace: &Path) -> Child {
    support::migrate_data_home(&workspace.join(".run/dev-state/data"));
    support::server_command(workspace, &[])
        .args([
            "--hermetic",
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

fn staging_directory(workspace: &Path) -> PathBuf {
    workspace.join(".run/dev-state/data/uploads")
}

fn reason(status: &Status) -> ErrorReason {
    ErrorReason::try_from(ErrorDetail::decode(status.details()).unwrap().reason).unwrap()
}

/// Invented bytes that differ from chunk to chunk, so a chunk written twice or out of place shows.
fn synthetic_file(size_bytes: usize) -> Vec<u8> {
    (0..size_bytes)
        .map(|index| u8::try_from((index * 7 + index / CHUNK_BYTES) % 251).unwrap())
        .collect()
}

fn directory_session(
    directory: &Path,
    file_name: &str,
    size_bytes: usize,
) -> CreateUploadSessionRequest {
    CreateUploadSessionRequest {
        destination: Some(create_upload_session_request::Destination::DirectoryPath(
            directory.to_string_lossy().into_owned(),
        )),
        file_name: file_name.to_owned(),
        size_bytes: u64::try_from(size_bytes).unwrap(),
    }
}

async fn append(
    files: &mut FileServiceClient<Channel>,
    session: &str,
    offset: usize,
    data: &[u8],
) -> Result<u64, Status> {
    files
        .append_upload_chunk(AppendUploadChunkRequest {
            upload_session_id: session.to_owned(),
            offset_bytes: u64::try_from(offset).unwrap(),
            data: data.to_vec(),
        })
        .await
        .map(|response| response.into_inner().staged_size_bytes)
}

async fn staged(files: &mut FileServiceClient<Channel>, session: &str) -> Result<u64, Status> {
    files
        .get_upload_session(GetUploadSessionRequest {
            upload_session_id: session.to_owned(),
        })
        .await
        .map(|response| response.into_inner().staged_size_bytes)
}

async fn commit(files: &mut FileServiceClient<Channel>, session: &str) -> Result<String, Status> {
    files
        .commit_upload_session(CommitUploadSessionRequest {
            upload_session_id: session.to_owned(),
        })
        .await
        .map(|response| response.into_inner().path)
}

/// Sends a browser-style gRPC-Web chunk request over HTTP/1.1, stopping after `body_bytes_max`
/// bytes of its body and dropping the connection, as a phone losing its uplink mid-chunk does.
/// Returns the response head of a request sent whole.
fn send_browser_chunk(
    port: u16,
    session: &str,
    offset: usize,
    data: &[u8],
    body_bytes_max: usize,
) -> String {
    let message = AppendUploadChunkRequest {
        upload_session_id: session.to_owned(),
        offset_bytes: u64::try_from(offset).unwrap(),
        data: data.to_vec(),
    }
    .encode_to_vec();
    let mut body = vec![0];
    body.extend_from_slice(&u32::try_from(message.len()).unwrap().to_be_bytes());
    body.extend_from_slice(&message);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "POST /mimux.v1.FileService/AppendUploadChunk HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\n\
         content-type: application/grpc-web+proto\r\nx-grpc-web: 1\r\nconnection: close\r\n\
         authorization: Bearer {}\r\ncontent-length: {}\r\n\r\n",
        support::test_credential(),
        body.len(),
    )
    .unwrap();
    let sent = body_bytes_max.min(body.len());
    stream.write_all(&body[..sent]).unwrap();
    stream.flush().unwrap();
    if sent < body.len() {
        std::thread::sleep(Duration::from_millis(100));
        stream.shutdown(std::net::Shutdown::Both).unwrap();
        return String::new();
    }
    let mut response = Vec::new();
    std::io::Read::read_to_end(&mut stream, &mut response).unwrap();
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_chunk_resumes_from_the_staged_length_and_commits_once() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let inbox = home.path().join("inbox");
    std::fs::create_dir(&inbox).unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut files = FileServiceClient::new(support::connect(server.port()).await)
        .max_encoding_message_size(2 * CHUNK_BYTES);
    let data = synthetic_file(3 * CHUNK_BYTES + 123);

    let created = files
        .create_upload_session(directory_session(&inbox, "clip.mov", data.len()))
        .await
        .unwrap()
        .into_inner();
    let session = created.upload_session_id;
    assert_eq!(
        created.chunk_size_bytes_max,
        u64::try_from(CHUNK_BYTES).unwrap()
    );
    let first = &data[..CHUNK_BYTES];
    let response = send_browser_chunk(server.port(), &session, 0, first, usize::MAX);
    assert!(
        response.starts_with("HTTP/1.1 200") && response.contains("grpc-status:0"),
        "{response}"
    );
    assert_eq!(
        staged(&mut files, &session).await.unwrap(),
        u64::try_from(CHUNK_BYTES).unwrap()
    );

    let second = &data[CHUNK_BYTES..2 * CHUNK_BYTES];
    send_browser_chunk(
        server.port(),
        &session,
        CHUNK_BYTES,
        second,
        CHUNK_BYTES / 2,
    );
    assert_eq!(
        staged(&mut files, &session).await.unwrap(),
        u64::try_from(CHUNK_BYTES).unwrap(),
        "an interrupted chunk stages nothing"
    );
    assert_eq!(
        append(&mut files, &session, 0, first).await.unwrap(),
        u64::try_from(CHUNK_BYTES).unwrap(),
        "a chunk retried after its response was lost is acknowledged without writing"
    );
    let mut offset = CHUNK_BYTES;
    while offset < data.len() {
        let end = (offset + CHUNK_BYTES).min(data.len());
        assert_eq!(
            append(&mut files, &session, offset, &data[offset..end])
                .await
                .unwrap(),
            u64::try_from(end).unwrap()
        );
        offset = end;
    }
    let beyond = append(&mut files, &session, data.len(), b"x")
        .await
        .unwrap_err();
    assert_eq!(beyond.code(), Code::OutOfRange);

    let path = commit(&mut files, &session).await.unwrap();
    assert_eq!(Path::new(&path), inbox.join("clip.mov"));
    assert!(
        std::fs::read(&path).unwrap() == data,
        "the stored file matches what was sent"
    );
    assert_eq!(
        commit(&mut files, &session).await.unwrap(),
        path,
        "a retried commit"
    );
    assert_eq!(
        std::fs::read_dir(staging_directory(workspace.path()))
            .unwrap()
            .count(),
        0
    );

    let taken = files
        .create_upload_session(directory_session(&inbox, "clip.mov", 1))
        .await
        .unwrap_err();
    assert_eq!(taken.code(), Code::AlreadyExists);
}

#[tokio::test(flavor = "multi_thread")]
async fn incomplete_abandoned_and_forgotten_sessions_are_refused() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let inbox = home.path().join("inbox");
    std::fs::create_dir(&inbox).unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut files = FileServiceClient::new(support::connect(server.port()).await);
    let session = files
        .create_upload_session(directory_session(&inbox, "notes.txt", 10))
        .await
        .unwrap()
        .into_inner()
        .upload_session_id;
    append(&mut files, &session, 0, b"half.").await.unwrap();

    let incomplete = commit(&mut files, &session).await.unwrap_err();
    assert_eq!(incomplete.code(), Code::FailedPrecondition);
    assert_eq!(reason(&incomplete), ErrorReason::UploadSessionIncomplete);
    assert_eq!(
        ErrorDetail::decode(incomplete.details())
            .unwrap()
            .size_bytes,
        Some(5)
    );
    files
        .delete_upload_session(DeleteUploadSessionRequest {
            upload_session_id: session.clone(),
        })
        .await
        .unwrap();
    let deleted = staged(&mut files, &session).await.unwrap_err();
    assert_eq!(deleted.code(), Code::NotFound);
    assert_eq!(reason(&deleted), ErrorReason::UploadSessionNotFound);
    assert_eq!(
        std::fs::read_dir(staging_directory(workspace.path()))
            .unwrap()
            .count(),
        0
    );

    let session = files
        .create_upload_session(directory_session(&inbox, "notes.txt", 10))
        .await
        .unwrap()
        .into_inner()
        .upload_session_id;
    append(&mut files, &session, 0, b"half.").await.unwrap();
    let server = server.restart(|port| spawn_hermetic_server(port, home.path(), workspace.path()));
    let mut files = FileServiceClient::new(support::connect(server.port()).await);
    let forgotten = append(&mut files, &session, 5, b"rest.").await.unwrap_err();
    assert_eq!(reason(&forgotten), ErrorReason::UploadSessionNotFound);
    assert_eq!(
        std::fs::read_dir(staging_directory(workspace.path()))
            .unwrap()
            .count(),
        0,
        "a restarted server deletes what the previous one staged"
    );
    assert!(!inbox.join("notes.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn project_sessions_check_the_destination_and_number_taken_names() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let root = home.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = support::connect(server.port()).await;
    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "UP", "Uploads", &root, "uploads",
        )))
        .await
        .unwrap();
    let mut files = FileServiceClient::new(channel);
    let destination = root.join(".mimux/uploaded");
    let project_session = |directory: &Path| CreateUploadSessionRequest {
        destination: Some(create_upload_session_request::Destination::Project(
            UploadSessionProjectDestination {
                project_id: "UP".to_owned(),
                directory_path: Some(directory.to_string_lossy().into_owned()),
            },
        )),
        file_name: "note.md".to_owned(),
        size_bytes: 4,
    };

    let changed = files
        .create_upload_session(project_session(&root.join("elsewhere")))
        .await
        .unwrap_err();
    assert_eq!(reason(&changed), ErrorReason::UploadDestinationChanged);
    let mut paths = Vec::new();
    for _ in 0..2 {
        let session = files
            .create_upload_session(project_session(&destination))
            .await
            .unwrap()
            .into_inner()
            .upload_session_id;
        append(&mut files, &session, 0, b"note").await.unwrap();
        paths.push(PathBuf::from(commit(&mut files, &session).await.unwrap()));
    }

    assert_eq!(
        paths,
        [destination.join("note.md"), destination.join("note (1).md")]
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".mimux/.gitignore")).unwrap(),
        "*\n"
    );
}
