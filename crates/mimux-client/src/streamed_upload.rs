//! Unary gRPC-Web uploads whose file bytes follow a small encoded prefix on the wire, so a
//! browser can send them straight from a file without copying them into WebAssembly memory.

#[cfg(feature = "grpc-web")]
mod browser;

use std::{marker::PhantomData, time::Duration};

use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use mimux_wire::pb::{
    AppendUploadChunkRequest, AppendUploadChunkResponse, UploadFileRequest, UploadFileResponse,
    UploadProjectFileRequest, UploadProjectFileResponse, file_service_server,
};
use prost::{
    Message,
    encoding::{WireType, encode_key, encode_varint},
};
use tonic::{Code, Status};

use crate::{RpcError, upload_chunk_request_timeout, upload_request_timeout};

const FRAME_HEADER_SIZE_BYTES: usize = 5;
const FRAME_FLAG_TRAILERS: u8 = 0x80;
const UPLOAD_FILE_DATA_FIELD: u32 = 3;
const UPLOAD_PROJECT_FILE_DATA_FIELD: u32 = 4;
const APPEND_UPLOAD_CHUNK_DATA_FIELD: u32 = 3;

/// A unary gRPC-Web request whose final `bytes` field is the [`Self::data_size_bytes`] bytes sent
/// after [`Self::prefix`].
#[derive(Debug)]
pub struct StreamedUpload<Response> {
    method_path: String,
    prefix: Vec<u8>,
    data_size_bytes: u64,
    timeout: Duration,
    response: PhantomData<fn() -> Response>,
}

#[derive(Debug, thiserror::Error)]
#[error("a {data_size_bytes}-byte upload does not fit in one gRPC message")]
pub struct StreamedUploadTooLarge {
    data_size_bytes: u64,
}

impl StreamedUpload<UploadFileResponse> {
    pub fn upload_file(
        directory_path: String,
        file_name: String,
        data_size_bytes: u64,
    ) -> Result<Self, StreamedUploadTooLarge> {
        let fields = UploadFileRequest {
            directory_path,
            file_name,
            data: Vec::new(),
        };
        Self::new(
            "UploadFile",
            &fields,
            UPLOAD_FILE_DATA_FIELD,
            data_size_bytes,
            upload_request_timeout(data_size_bytes),
        )
    }
}

impl StreamedUpload<UploadProjectFileResponse> {
    /// Uploads into this machine's project once its destination is still `directory_path`, the
    /// one the user confirmed.
    pub fn upload_project_file(
        project_id: String,
        directory_path: String,
        file_name: String,
        data_size_bytes: u64,
    ) -> Result<Self, StreamedUploadTooLarge> {
        let fields = UploadProjectFileRequest {
            project_id,
            directory_path: Some(directory_path),
            file_name,
            data: Vec::new(),
            host: None,
        };
        Self::new(
            "UploadProjectFile",
            &fields,
            UPLOAD_PROJECT_FILE_DATA_FIELD,
            data_size_bytes,
            upload_request_timeout(data_size_bytes),
        )
    }

    /// Uploads into the current destination of `host`'s project, which that host's own Mimux
    /// resolves, so the caller confirms no folder.
    pub fn upload_remote_project_file(
        project_id: String,
        host: String,
        file_name: String,
        data_size_bytes: u64,
    ) -> Result<Self, StreamedUploadTooLarge> {
        let fields = UploadProjectFileRequest {
            project_id,
            directory_path: None,
            file_name,
            data: Vec::new(),
            host: Some(host),
        };
        Self::new(
            "UploadProjectFile",
            &fields,
            UPLOAD_PROJECT_FILE_DATA_FIELD,
            data_size_bytes,
            upload_request_timeout(data_size_bytes),
        )
    }
}

impl StreamedUpload<AppendUploadChunkResponse> {
    /// Sends `data_size_bytes` bytes of a resumable upload starting at `offset_bytes`, with a
    /// timeout short enough to notice a stalled connection and resume.
    pub fn append_upload_chunk(
        upload_session_id: String,
        offset_bytes: u64,
        data_size_bytes: u64,
    ) -> Result<Self, StreamedUploadTooLarge> {
        let fields = AppendUploadChunkRequest {
            upload_session_id,
            offset_bytes,
            data: Vec::new(),
        };
        Self::new(
            "AppendUploadChunk",
            &fields,
            APPEND_UPLOAD_CHUNK_DATA_FIELD,
            data_size_bytes,
            upload_chunk_request_timeout(data_size_bytes),
        )
    }
}

impl<Response: Message + Default> StreamedUpload<Response> {
    fn new(
        method: &str,
        fields_without_data: &impl Message,
        data_field: u32,
        data_size_bytes: u64,
        timeout: Duration,
    ) -> Result<Self, StreamedUploadTooLarge> {
        let mut message_prefix = fields_without_data.encode_to_vec();
        encode_key(data_field, WireType::LengthDelimited, &mut message_prefix);
        encode_varint(data_size_bytes, &mut message_prefix);
        let message_size_bytes = u64::try_from(message_prefix.len())
            .ok()
            .and_then(|prefix_size_bytes| prefix_size_bytes.checked_add(data_size_bytes))
            .and_then(|size_bytes| u32::try_from(size_bytes).ok())
            .ok_or(StreamedUploadTooLarge { data_size_bytes })?;
        let mut prefix = Vec::with_capacity(FRAME_HEADER_SIZE_BYTES + message_prefix.len());
        prefix.push(0);
        prefix.extend_from_slice(&message_size_bytes.to_be_bytes());
        prefix.extend_from_slice(&message_prefix);
        Ok(Self {
            method_path: format!("/{}/{method}", file_service_server::SERVICE_NAME),
            prefix,
            data_size_bytes,
            timeout,
            response: PhantomData,
        })
    }

    #[must_use]
    pub fn method_path(&self) -> &str {
        &self.method_path
    }

    /// The gRPC-Web frame header and every encoded byte of the message before its data.
    #[must_use]
    pub fn prefix(&self) -> &[u8] {
        &self.prefix
    }

    #[must_use]
    pub const fn data_size_bytes(&self) -> u64 {
        self.data_size_bytes
    }

    /// How long the request may take before the client abandons it.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        self.timeout
    }
}

/// Decodes a unary gRPC-Web response from its HTTP status, `name: value` header lines, and body.
pub fn decode_unary_response<Response: Message + Default>(
    http_status: u16,
    header_lines: &str,
    body: &[u8],
) -> Result<Response, RpcError> {
    if let Some(status) = Status::from_header_map(&parse_header_lines(header_lines))
        && status.code() != Code::Ok
    {
        return Err(RpcError::from_status(&status));
    }
    if http_status != StatusCode::OK.as_u16() {
        return Err(RpcError::from_status(&status_from_http(http_status)));
    }
    let frames = ResponseFrames::parse(body).ok_or_else(RpcError::invalid_response)?;
    if let Some(status) = frames.trailers.as_ref().and_then(Status::from_header_map)
        && status.code() != Code::Ok
    {
        return Err(RpcError::from_status(&status));
    }
    frames
        .message
        .and_then(|message| Response::decode(message).ok())
        .ok_or_else(RpcError::invalid_response)
}

struct ResponseFrames<'body> {
    message: Option<&'body [u8]>,
    trailers: Option<HeaderMap>,
}

impl<'body> ResponseFrames<'body> {
    fn parse(mut body: &'body [u8]) -> Option<Self> {
        let mut frames = Self {
            message: None,
            trailers: None,
        };
        while !body.is_empty() {
            if frames.trailers.is_some() {
                return None;
            }
            let (header, rest) = body.split_at_checked(FRAME_HEADER_SIZE_BYTES)?;
            let (&flags, length) = header.split_first()?;
            let length = usize::try_from(u32::from_be_bytes(length.try_into().ok()?)).ok()?;
            let (payload, rest) = rest.split_at_checked(length)?;
            body = rest;
            match flags {
                0 if frames.message.is_none() => frames.message = Some(payload),
                FRAME_FLAG_TRAILERS => {
                    frames.trailers = Some(parse_header_lines(std::str::from_utf8(payload).ok()?));
                }
                _ => return None,
            }
        }
        Some(frames)
    }
}

/// Parses HTTP/1-style `name: value` lines, which carry both XHR response headers and gRPC-Web
/// trailers, skipping lines that are not valid headers.
fn parse_header_lines(lines: &str) -> HeaderMap {
    lines
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((
                HeaderName::from_bytes(name.trim().as_bytes()).ok()?,
                HeaderValue::from_str(value.trim()).ok()?,
            ))
        })
        .collect()
}

/// Mirrors tonic's mapping for responses that carry no `grpc-status`.
fn status_from_http(http_status: u16) -> Status {
    let code = match StatusCode::from_u16(http_status) {
        Ok(StatusCode::BAD_REQUEST) => Code::Internal,
        Ok(StatusCode::UNAUTHORIZED) => Code::Unauthenticated,
        Ok(StatusCode::FORBIDDEN) => Code::PermissionDenied,
        Ok(StatusCode::NOT_FOUND) => Code::Unimplemented,
        Ok(
            StatusCode::TOO_MANY_REQUESTS
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT,
        ) => Code::Unavailable,
        _ => Code::Unknown,
    };
    Status::new(
        code,
        format!("grpc-status missing from an HTTP {http_status} response"),
    )
}

/// How much of a request body the browser has sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadProgress {
    sent_bytes: u64,
    total_bytes: u64,
}

impl UploadProgress {
    #[must_use]
    pub fn new(sent_bytes: u64, total_bytes: u64) -> Self {
        Self {
            sent_bytes: sent_bytes.min(total_bytes),
            total_bytes,
        }
    }

    #[must_use]
    pub const fn sent_bytes(self) -> u64 {
        self.sent_bytes
    }

    /// Whole percent sent, rounded down so 100 means every byte was sent.
    #[must_use]
    pub fn percent(self) -> u8 {
        if self.total_bytes == 0 {
            return 100;
        }
        let percent = u128::from(self.sent_bytes) * 100 / u128::from(self.total_bytes);
        u8::try_from(percent).unwrap_or(100)
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use mimux_wire::pb::{ErrorDetail, ErrorReason};

    use super::*;

    fn wire_body(upload: &StreamedUpload<impl Message + Default>, data: &[u8]) -> Vec<u8> {
        [upload.prefix(), data].concat()
    }

    fn unframed_message(body: &[u8]) -> &[u8] {
        let length = u32::from_be_bytes(body[1..FRAME_HEADER_SIZE_BYTES].try_into().unwrap());
        assert_eq!(body[0], 0);
        assert_eq!(
            usize::try_from(length).unwrap(),
            body.len() - FRAME_HEADER_SIZE_BYTES
        );
        &body[FRAME_HEADER_SIZE_BYTES..]
    }

    fn frame(flags: u8, payload: &[u8]) -> Vec<u8> {
        let length = u32::try_from(payload.len()).unwrap();
        [&[flags][..], &length.to_be_bytes(), payload].concat()
    }

    #[test]
    fn prefixes_and_data_form_the_complete_request_messages() {
        let data = b"\x00\x01binary\xff".repeat(300);
        let size = u64::try_from(data.len()).unwrap();

        let upload =
            StreamedUpload::upload_file("/tmp/inbox".to_owned(), "a.ogg".to_owned(), size).unwrap();
        let request =
            UploadFileRequest::decode(unframed_message(&wire_body(&upload, &data))).unwrap();
        assert_eq!(upload.method_path(), "/mimux.v1.FileService/UploadFile");
        assert_eq!(
            request,
            UploadFileRequest {
                directory_path: "/tmp/inbox".to_owned(),
                file_name: "a.ogg".to_owned(),
                data: data.clone(),
            }
        );

        let upload = StreamedUpload::upload_project_file(
            "MUX".to_owned(),
            "/work/mux/.mimux/uploads".to_owned(),
            "a.ogg".to_owned(),
            size,
        )
        .unwrap();
        let request =
            UploadProjectFileRequest::decode(unframed_message(&wire_body(&upload, &data))).unwrap();
        assert_eq!(
            upload.method_path(),
            "/mimux.v1.FileService/UploadProjectFile"
        );
        assert_eq!(
            request,
            UploadProjectFileRequest {
                project_id: "MUX".to_owned(),
                directory_path: Some("/work/mux/.mimux/uploads".to_owned()),
                file_name: "a.ogg".to_owned(),
                data: data.clone(),
                host: None,
            }
        );

        let upload = StreamedUpload::upload_remote_project_file(
            "MUX".to_owned(),
            "notebook".to_owned(),
            "a.ogg".to_owned(),
            size,
        )
        .unwrap();
        let request =
            UploadProjectFileRequest::decode(unframed_message(&wire_body(&upload, &data))).unwrap();
        assert_eq!(
            request,
            UploadProjectFileRequest {
                project_id: "MUX".to_owned(),
                directory_path: None,
                file_name: "a.ogg".to_owned(),
                data,
                host: Some("notebook".to_owned()),
            }
        );
    }

    #[test]
    fn chunk_prefixes_and_data_form_the_append_request() {
        let data = b"\x00chunk\xff".repeat(100);
        let upload = StreamedUpload::append_upload_chunk(
            "ab".repeat(16),
            4096,
            u64::try_from(data.len()).unwrap(),
        )
        .unwrap();

        let request =
            AppendUploadChunkRequest::decode(unframed_message(&wire_body(&upload, &data))).unwrap();

        assert_eq!(
            upload.method_path(),
            "/mimux.v1.FileService/AppendUploadChunk"
        );
        assert_eq!(
            request,
            AppendUploadChunkRequest {
                upload_session_id: "ab".repeat(16),
                offset_bytes: 4096,
                data,
            }
        );
        assert!(upload.timeout() < upload_request_timeout(1024 * 1024));
    }

    #[test]
    fn empty_files_still_send_their_data_field() {
        let upload = StreamedUpload::upload_file("/tmp".to_owned(), "empty".to_owned(), 0).unwrap();

        let request = UploadFileRequest::decode(unframed_message(upload.prefix())).unwrap();

        assert_eq!(request.data, Vec::<u8>::new());
    }

    #[test]
    fn uploads_beyond_one_grpc_frame_are_rejected() {
        let too_large = u64::from(u32::MAX);

        assert!(StreamedUpload::upload_file("/tmp".to_owned(), "a".to_owned(), too_large).is_err());
    }

    #[test]
    fn successful_responses_decode_their_message() {
        let response = UploadFileResponse {
            path: "/tmp/a".to_owned(),
            size_bytes: 1,
        };
        let body = [
            frame(0, &response.encode_to_vec()),
            frame(FRAME_FLAG_TRAILERS, b"grpc-status: 0\r\ngrpc-message: \r\n"),
        ]
        .concat();

        let decoded = decode_unary_response::<UploadFileResponse>(
            200,
            "content-type: application/grpc-web+proto\r\n",
            &body,
        )
        .unwrap();

        assert_eq!(decoded, response);
    }

    #[test]
    fn trailer_and_header_statuses_keep_their_typed_details() {
        let detail = ErrorDetail {
            reason: ErrorReason::FileTooLarge.into(),
            max_size_bytes: Some(10),
            ..ErrorDetail::default()
        };
        let status = Status::with_details(
            Code::ResourceExhausted,
            "uploaded file is too large",
            detail.encode_to_vec().into(),
        );
        let mut status_headers = HeaderMap::new();
        status.add_header(&mut status_headers).unwrap();
        let status_lines = status_headers
            .iter()
            .fold(String::new(), |mut lines, (name, value)| {
                writeln!(lines, "{name}: {}\r", value.to_str().unwrap()).unwrap();
                lines
            });

        let from_trailers = decode_unary_response::<UploadFileResponse>(
            200,
            "",
            &frame(FRAME_FLAG_TRAILERS, status_lines.as_bytes()),
        )
        .unwrap_err();
        let from_headers =
            decode_unary_response::<UploadFileResponse>(200, &status_lines, &[]).unwrap_err();

        for error in [from_trailers, from_headers] {
            assert_eq!(error.code(), Code::ResourceExhausted);
            assert_eq!(error.detail(), Some(&detail));
        }
    }

    #[test]
    fn statusless_http_failures_follow_the_grpc_mapping() {
        for (http_status, code) in [
            (401, Code::Unauthenticated),
            (503, Code::Unavailable),
            (500, Code::Unknown),
        ] {
            let error =
                decode_unary_response::<UploadFileResponse>(http_status, "", &[]).unwrap_err();
            assert_eq!(error.code(), code, "{http_status}");
        }
    }

    #[test]
    fn malformed_bodies_are_invalid_responses() {
        let message = frame(0, &UploadFileResponse::default().encode_to_vec());

        for body in [
            Vec::new(),
            vec![0, 0, 0],
            vec![0, 0, 0, 0, 9, 1],
            frame(0x01, b"x"),
            [message.clone(), message].concat(),
        ] {
            let error = decode_unary_response::<UploadFileResponse>(200, "", &body).unwrap_err();
            assert_eq!(error.code(), Code::DataLoss, "{body:?}");
        }
    }

    #[test]
    fn unsupported_frame_flags_are_invalid_responses() {
        let response = UploadFileResponse::default().encode_to_vec();
        for flags in [0x01, 0x02, 0x40, 0x7f, 0x81, 0x82, 0xff] {
            for body in [
                frame(flags, &response),
                [frame(0, &response), frame(flags, b"grpc-status: 0\r\n")].concat(),
            ] {
                let error =
                    decode_unary_response::<UploadFileResponse>(200, "", &body).unwrap_err();
                assert_eq!(error.code(), Code::DataLoss, "flags {flags:#04x}");
            }
        }
    }

    #[test]
    fn trailers_must_end_the_unary_response() {
        let message = frame(0, &UploadFileResponse::default().encode_to_vec());
        let success = frame(FRAME_FLAG_TRAILERS, b"grpc-status: 0\r\n");
        let failure = frame(FRAME_FLAG_TRAILERS, b"grpc-status: 7\r\n");
        for body in [
            [success.clone(), message.clone()].concat(),
            [message.clone(), success.clone(), success.clone()].concat(),
            [message, failure, success].concat(),
        ] {
            let error = decode_unary_response::<UploadFileResponse>(200, "", &body).unwrap_err();
            assert_eq!(error.code(), Code::DataLoss, "{body:?}");
        }
    }

    #[test]
    fn progress_reports_whole_sent_percent() {
        assert_eq!(UploadProgress::new(0, 200).percent(), 0);
        assert_eq!(UploadProgress::new(199, 200).percent(), 99);
        assert_eq!(UploadProgress::new(200, 200).percent(), 100);
        assert_eq!(UploadProgress::new(300, 200).percent(), 100);
        assert_eq!(UploadProgress::new(0, 0).percent(), 100);
    }
}
