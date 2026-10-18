use std::{borrow::Cow, rc::Rc, sync::Arc, time::Duration};

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb::ReadFileRequest;

use crate::{
    shared::{error::log_error, grpc::RequestError},
    views::files::{source_document::SourceDocument, syntax_tokens::SyntaxTokens},
};

#[derive(Debug)]
pub(crate) struct FileContent {
    content_type: String,
    data: FileData,
}

#[derive(Debug)]
enum FileData {
    Text(Arc<SourceDocument>),
    Bytes(Vec<u8>),
}

impl FileContent {
    fn new(content_type: String, bytes: Vec<u8>, syntax_tokens: Option<SyntaxTokens>) -> Self {
        let data = if is_text_content(&content_type) {
            match String::from_utf8(bytes) {
                Ok(text) => FileData::Text(Arc::new(SourceDocument::new(
                    text,
                    syntax_tokens.unwrap_or_default(),
                ))),
                Err(error) => FileData::Bytes(error.into_bytes()),
            }
        } else {
            FileData::Bytes(bytes)
        };
        Self { content_type, data }
    }

    pub(crate) fn content_type(&self) -> &str {
        &self.content_type
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        match &self.data {
            FileData::Text(text) => text.as_str().as_bytes(),
            FileData::Bytes(bytes) => bytes,
        }
    }

    /// Returns tokens validated against [`Self::bytes`].
    pub(crate) fn syntax_tokens(&self) -> Option<&SyntaxTokens> {
        match &self.data {
            FileData::Text(text) => Some(text.tokens()),
            FileData::Bytes(_) => None,
        }
    }

    pub(crate) fn text_lossy(&self) -> Option<Cow<'_, str>> {
        match &self.data {
            FileData::Text(text) => Some(Cow::Borrowed(text.as_str())),
            FileData::Bytes(bytes) => {
                is_text_content(&self.content_type).then(|| String::from_utf8_lossy(bytes))
            }
        }
    }

    pub(super) fn source_document(&self) -> Option<Arc<SourceDocument>> {
        match &self.data {
            FileData::Text(text) => Some(Arc::clone(text)),
            FileData::Bytes(_) => self.text_lossy().map(|text| {
                Arc::new(SourceDocument::new(
                    text.into_owned(),
                    SyntaxTokens::default(),
                ))
            }),
        }
    }
}

pub(crate) type ReadFileResource =
    Signal<Option<Result<Rc<FileContent>, RequestError>>, LocalStorage>;

fn read_file_query() -> QueryScopeLocal<String, Result<Rc<FileContent>, RequestError>> {
    QueryScopeLocal::new(read_file)
        .with_options(QueryOptions::new().with_stale_time(Duration::from_mins(5)))
}

pub(crate) fn use_read_file(path: String) -> ReadFileResource {
    let query_client = expect_context::<QueryClient>();
    let path = StoredValue::new(path);
    let resource = query_client.local_resource(read_file_query(), move || path.get_value());
    Signal::derive_local(move || {
        resource
            .get()
            .or_else(|| query_client.get_cached_query(read_file_query(), path.get_value()))
    })
}

pub(crate) fn use_file_fetching(path: impl Fn() -> Option<String> + 'static) -> Signal<bool> {
    expect_context::<QueryClient>().subscribe_is_fetching_local(read_file_query(), path)
}

pub(crate) fn invalidate_file(query_client: QueryClient, path: &str) {
    query_client.invalidate_query(read_file_query(), path.to_owned());
}

async fn read_file(path: String) -> Result<Rc<FileContent>, RequestError> {
    let grpc_client = expect_context::<MimuxClient>();
    let response = grpc_client
        .files()
        .read_file(request(ReadFileRequest { path }))
        .await?
        .into_inner();
    // Highlighting is optional, so a malformed highlight still previews as plain text.
    let syntax_tokens = response.syntax_highlight.and_then(|highlight| {
        SyntaxTokens::decode(&highlight, &response.data)
            .inspect_err(|error| log_error("decoding file preview syntax tokens failed", *error))
            .ok()
    });
    Ok(Rc::new(FileContent::new(
        response.content_type,
        response.data,
        syntax_tokens,
    )))
}

fn is_text_content(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or("").trim();
    essence.starts_with("text/")
        || essence.ends_with("+json")
        || essence.ends_with("+xml")
        || matches!(
            essence,
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/toml"
                | "application/x-sh"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_content_covers_text_json_xml_and_charset_params() {
        assert!(is_text_content("text/plain; charset=utf-8"));
        assert!(is_text_content("text/markdown"));
        assert!(is_text_content("application/json"));
        assert!(is_text_content("image/svg+xml"));
        assert!(!is_text_content("application/octet-stream"));
        assert!(!is_text_content("image/png"));
        assert!(!is_text_content("application/pdf"));
    }

    #[test]
    fn text_previews_keep_the_original_utf8_bytes() {
        let bytes = "fn café() {}\r\n".as_bytes().to_vec();
        let tokens = SyntaxTokens::decode(
            &mimux_wire::pb::SyntaxHighlight {
                token_byte_gaps: vec![0],
                token_byte_lengths: vec![2],
                token_classes: vec![i32::from(mimux_wire::pb::SyntaxTokenClass::Keyword)],
            },
            &bytes,
        )
        .unwrap();
        let content = FileContent::new("text/plain".to_owned(), bytes.clone(), Some(tokens));

        assert_eq!(content.bytes(), bytes);
        assert_eq!(content.text_lossy().as_deref(), Some("fn café() {}\r\n"));
        assert_eq!(
            content.source_document().unwrap().as_str(),
            "fn café() {}\r\n"
        );
        assert_eq!(
            content
                .source_document()
                .unwrap()
                .tokens()
                .segments(0..2)
                .collect::<Vec<_>>(),
            [(
                0..2,
                Some(crate::views::files::syntax_tokens::SyntaxTokenClass::Keyword)
            )],
        );
    }

    #[test]
    fn invalid_utf8_previews_lossily_without_changing_download_bytes() {
        let bytes = vec![b'a', 0xff, b'\n'];
        let content = FileContent::new("text/plain".to_owned(), bytes.clone(), None);

        assert_eq!(content.bytes(), bytes);
        assert_eq!(content.text_lossy().as_deref(), Some("a\u{fffd}\n"));
        assert_eq!(content.source_document().unwrap().as_str(), "a\u{fffd}\n");
        assert!(content.syntax_tokens().is_none());
    }

    #[test]
    fn binary_content_does_not_become_a_source_preview() {
        let bytes = b"valid UTF-8 in a binary file".to_vec();
        let content = FileContent::new("application/octet-stream".to_owned(), bytes.clone(), None);

        assert_eq!(content.bytes(), bytes);
        assert!(content.text_lossy().is_none());
        assert!(content.source_document().is_none());
    }
}
