#![cfg(test)]

//! Sends streamed uploads through the same tonic-web routing the server uses.

use std::{
    fmt::Write as _,
    sync::{Arc, Mutex},
};

use mimux_client::streamed_upload::{StreamedUpload, decode_unary_response};
use mimux_wire::pb::{
    AppendUploadChunkRequest, AppendUploadChunkResponse, CommitUploadSessionRequest,
    CommitUploadSessionResponse, CreateUploadSessionRequest, CreateUploadSessionResponse,
    DeleteUploadSessionRequest, DeleteUploadSessionResponse, ErrorDetail, ErrorReason,
    GetProfileFileScopeRequest, GetProfileFileScopeResponse, GetUploadFileConstraintsRequest,
    GetUploadFileConstraintsResponse, GetUploadSessionRequest, GetUploadSessionResponse,
    ListDirectoryRequest, ListDirectoryResponse, ReadFileRequest, ReadFileResponse,
    SearchFilesRequest, SearchFilesResponse, UploadFileRequest, UploadFileResponse,
    UploadProjectFileRequest, UploadProjectFileResponse,
    file_service_server::{FileService, FileServiceServer},
};
use prost::Message;
use tonic::{Code, Request, Response, Status, service::LayerExt as _};

const TAKEN_FILE_NAME: &str = "taken.ogg";

#[derive(Clone, Default)]
struct RecordingFiles {
    uploads: Arc<Mutex<Vec<UploadFileRequest>>>,
    project_uploads: Arc<Mutex<Vec<UploadProjectFileRequest>>>,
    chunks: Arc<Mutex<Vec<AppendUploadChunkRequest>>>,
}

#[tonic::async_trait]
impl FileService for RecordingFiles {
    async fn get_profile_file_scope(
        &self,
        _: Request<GetProfileFileScopeRequest>,
    ) -> Result<Response<GetProfileFileScopeResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn list_directory(
        &self,
        _: Request<ListDirectoryRequest>,
    ) -> Result<Response<ListDirectoryResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn read_file(
        &self,
        _: Request<ReadFileRequest>,
    ) -> Result<Response<ReadFileResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn search_files(
        &self,
        _: Request<SearchFilesRequest>,
    ) -> Result<Response<SearchFilesResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn get_upload_file_constraints(
        &self,
        _: Request<GetUploadFileConstraintsRequest>,
    ) -> Result<Response<GetUploadFileConstraintsResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn upload_project_file(
        &self,
        request: Request<UploadProjectFileRequest>,
    ) -> Result<Response<UploadProjectFileResponse>, Status> {
        let request = request.into_inner();
        let directory_path = request.directory_path.as_deref().unwrap_or_default();
        let path = format!("{directory_path}/{}", request.file_name);
        self.project_uploads.lock().unwrap().push(request);
        Ok(Response::new(UploadProjectFileResponse { path }))
    }

    async fn upload_file(
        &self,
        request: Request<UploadFileRequest>,
    ) -> Result<Response<UploadFileResponse>, Status> {
        let request = request.into_inner();
        if request.file_name == TAKEN_FILE_NAME {
            let detail = ErrorDetail {
                reason: ErrorReason::AlreadyExists.into(),
                ..ErrorDetail::default()
            };
            return Err(Status::with_details(
                Code::AlreadyExists,
                "uploaded file already exists",
                detail.encode_to_vec().into(),
            ));
        }
        let response = UploadFileResponse {
            path: format!("{}/{}", request.directory_path, request.file_name),
            size_bytes: u64::try_from(request.data.len()).unwrap(),
        };
        self.uploads.lock().unwrap().push(request);
        Ok(Response::new(response))
    }

    async fn create_upload_session(
        &self,
        _: Request<CreateUploadSessionRequest>,
    ) -> Result<Response<CreateUploadSessionResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn append_upload_chunk(
        &self,
        request: Request<AppendUploadChunkRequest>,
    ) -> Result<Response<AppendUploadChunkResponse>, Status> {
        let request = request.into_inner();
        let staged_size_bytes = request.offset_bytes + u64::try_from(request.data.len()).unwrap();
        self.chunks.lock().unwrap().push(request);
        Ok(Response::new(AppendUploadChunkResponse {
            staged_size_bytes,
        }))
    }

    async fn get_upload_session(
        &self,
        _: Request<GetUploadSessionRequest>,
    ) -> Result<Response<GetUploadSessionResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn commit_upload_session(
        &self,
        _: Request<CommitUploadSessionRequest>,
    ) -> Result<Response<CommitUploadSessionResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn delete_upload_session(
        &self,
        _: Request<DeleteUploadSessionRequest>,
    ) -> Result<Response<DeleteUploadSessionResponse>, Status> {
        Err(Status::unimplemented("not under test"))
    }
}

async fn serve(files: RecordingFiles) -> u16 {
    let router = tonic::service::Routes::new(
        tonic_web::GrpcWebLayer::new()
            .named_layer(FileServiceServer::new(files).max_decoding_message_size(usize::MAX)),
    )
    .into_axum_router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    port
}

async fn send<Response: Message + Default>(
    port: u16,
    upload: &StreamedUpload<Response>,
    data: &[u8],
) -> Result<Response, mimux_client::RpcError> {
    let response = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}{}", upload.method_path()))
        .header("content-type", "application/grpc-web+proto")
        .header("x-grpc-web", "1")
        .body([upload.prefix(), data].concat())
        .send()
        .await
        .unwrap();
    let http_status = response.status().as_u16();
    let header_lines = response
        .headers()
        .iter()
        .fold(String::new(), |mut lines, (name, value)| {
            writeln!(lines, "{name}: {}\r", value.to_str().unwrap()).unwrap();
            lines
        });
    let body = response.bytes().await.unwrap();
    decode_unary_response(http_status, &header_lines, &body)
}

#[tokio::test]
async fn streamed_uploads_round_trip_through_tonic_web() {
    let files = RecordingFiles::default();
    let port = serve(files.clone()).await;
    let data: Vec<u8> = (0..300 * 1024_u32)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect();
    let size_bytes = u64::try_from(data.len()).unwrap();
    let upload =
        StreamedUpload::upload_file("/inbox".to_owned(), "clip.ogg".to_owned(), size_bytes)
            .unwrap();
    let project_upload = StreamedUpload::upload_project_file(
        "MUX".to_owned(),
        "/work/.mimux/uploads".to_owned(),
        "clip.ogg".to_owned(),
        size_bytes,
    )
    .unwrap();

    let chunk = StreamedUpload::append_upload_chunk("ab".repeat(16), 7, size_bytes).unwrap();

    let uploaded = send(port, &upload, &data).await.unwrap();
    let project_uploaded = send(port, &project_upload, &data).await.unwrap();
    let appended = send(port, &chunk, &data).await.unwrap();

    assert_eq!(
        uploaded,
        UploadFileResponse {
            path: "/inbox/clip.ogg".to_owned(),
            size_bytes,
        }
    );
    assert_eq!(project_uploaded.path, "/work/.mimux/uploads/clip.ogg");
    assert_eq!(appended.staged_size_bytes, 7 + size_bytes);
    assert_eq!(
        *files.chunks.lock().unwrap(),
        [AppendUploadChunkRequest {
            upload_session_id: "ab".repeat(16),
            offset_bytes: 7,
            data: data.clone(),
        }]
    );
    assert_eq!(
        *files.uploads.lock().unwrap(),
        [UploadFileRequest {
            directory_path: "/inbox".to_owned(),
            file_name: "clip.ogg".to_owned(),
            data: data.clone(),
        }]
    );
    assert_eq!(
        *files.project_uploads.lock().unwrap(),
        [UploadProjectFileRequest {
            project_id: "MUX".to_owned(),
            directory_path: Some("/work/.mimux/uploads".to_owned()),
            file_name: "clip.ogg".to_owned(),
            data,
            host: None,
        }]
    );
}

#[tokio::test]
async fn streamed_upload_errors_keep_their_typed_details() {
    let port = serve(RecordingFiles::default()).await;
    let upload =
        StreamedUpload::upload_file("/inbox".to_owned(), TAKEN_FILE_NAME.to_owned(), 3).unwrap();

    let error = send(port, &upload, b"ogg").await.unwrap_err();

    assert_eq!(error.code(), Code::AlreadyExists);
    assert_eq!(error.reason(), Some(ErrorReason::AlreadyExists));
}
