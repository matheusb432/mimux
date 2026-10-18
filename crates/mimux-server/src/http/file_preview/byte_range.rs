use std::ops::Range;

use axum::{
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use mimux_application::files::read_file::FileContents;

enum ByteRange {
    Full,
    Partial(Range<usize>),
    Unsatisfiable,
}

impl ByteRange {
    fn from_headers(headers: &HeaderMap, length: usize) -> Self {
        if headers.contains_key(header::IF_RANGE) {
            return Self::Full;
        }
        let Some((first, last)) = headers
            .get(header::RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("bytes="))
            .and_then(|value| value.split_once('-'))
        else {
            return Self::Full;
        };
        if first.is_empty() {
            return match last.parse::<usize>() {
                Ok(0) => Self::Unsatisfiable,
                Ok(_) if length == 0 => Self::Unsatisfiable,
                Ok(suffix) => Self::Partial(length.saturating_sub(suffix)..length),
                Err(_) => Self::Full,
            };
        }
        let Ok(start) = first.parse::<usize>() else {
            return Self::Full;
        };
        let end = if last.is_empty() {
            length
        } else {
            let Ok(last) = last.parse::<usize>() else {
                return Self::Full;
            };
            if last < start {
                return Self::Full;
            }
            last.saturating_add(1).min(length)
        };
        if start >= length {
            Self::Unsatisfiable
        } else {
            Self::Partial(start..end)
        }
    }
}

pub(super) fn response(file: FileContents, headers: &HeaderMap, method: &Method) -> Response {
    let length = file.bytes.len();
    let bytes = bytes::Bytes::from(file.bytes);
    let headers_content = [
        (header::CONTENT_TYPE, file.content_type),
        (header::ACCEPT_RANGES, "bytes".to_owned()),
    ];
    let range = if method == Method::GET {
        ByteRange::from_headers(headers, length)
    } else {
        ByteRange::Full
    };
    match range {
        ByteRange::Full => (headers_content, bytes).into_response(),
        ByteRange::Partial(range) => {
            let content_range = format!("bytes {}-{}/{length}", range.start, range.end - 1);
            (
                StatusCode::PARTIAL_CONTENT,
                headers_content,
                [(header::CONTENT_RANGE, content_range)],
                bytes.slice(range),
            )
                .into_response()
        }
        ByteRange::Unsatisfiable => (
            StatusCode::RANGE_NOT_SATISFIABLE,
            headers_content,
            [(header::CONTENT_RANGE, format!("bytes */{length}"))],
        )
            .into_response(),
    }
}
