use std::{rc::Rc, time::Duration};

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb::ReadFileRequest;

use crate::{
    shared::{error::log_error, grpc::RequestError},
    views::files::syntax_tokens::SyntaxTokens,
};

#[derive(Clone, Debug)]
pub(crate) struct FileContent {
    content_type: String,
    bytes: Vec<u8>,
    syntax_tokens: Option<SyntaxTokens>,
}

impl FileContent {
    pub(crate) fn content_type(&self) -> &str {
        &self.content_type
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Returns tokens validated against [`Self::bytes`].
    pub(crate) const fn syntax_tokens(&self) -> Option<&SyntaxTokens> {
        self.syntax_tokens.as_ref()
    }

    pub(crate) fn text_lossy(&self) -> Option<String> {
        is_text_content(&self.content_type)
            .then(|| String::from_utf8_lossy(&self.bytes).into_owned())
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
    Ok(Rc::new(FileContent {
        content_type: response.content_type,
        bytes: response.data,
        syntax_tokens,
    }))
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
}
