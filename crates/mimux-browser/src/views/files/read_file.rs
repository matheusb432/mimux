use std::{borrow::Cow, cell::RefCell, collections::VecDeque, rc::Rc, sync::Arc, time::Duration};

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, read_file_request};
use mimux_models::{
    RemoteHost,
    file_preview::{
        PREVIEW_IMAGE_EDGE_PIXELS_MAX, PREVIEW_TEXT_BYTES_MAX, is_text_content_type,
        syntax_tokens::SyntaxTokens,
    },
};
use mimux_wire::{
    decode_syntax_highlight,
    pb::{self, ReadFileDataKind, ReadFilePreviewBounds, ReadFileRequest},
};

use crate::{
    shared::{error::log_error, grpc::RequestError},
    views::files::source_document::SourceDocument,
};

/// Bounds the earlier reads kept for conditional reads, beside the query cache that shares them.
const RECENT_READS_MAX: usize = 16;
const RECENT_READS_BYTES_MAX: usize = 8 * 1024 * 1024;

/// A file on this machine, or on a configured host whose own Mimux reads it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct FileLocation {
    pub(crate) host: Option<RemoteHost>,
    pub(crate) path: String,
}

impl FileLocation {
    pub(crate) const fn local(path: String) -> Self {
        Self { host: None, path }
    }

    /// Another file on the same machine, such as one a Markdown document links.
    pub(crate) fn sibling(&self, path: String) -> Self {
        Self {
            host: self.host.clone(),
            path,
        }
    }
}

/// How much of a file a read transfers.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) enum FileReadExtent {
    /// What a phone preview shows: the start of long text, images scaled for the screen, and no
    /// bytes of content it cannot show.
    #[default]
    Preview,
    Whole,
}

impl FileReadExtent {
    const fn bounds(self) -> Option<ReadFilePreviewBounds> {
        match self {
            Self::Preview => Some(ReadFilePreviewBounds {
                text_bytes_max: PREVIEW_TEXT_BYTES_MAX,
                image_edge_pixels_max: PREVIEW_IMAGE_EDGE_PIXELS_MAX,
            }),
            Self::Whole => None,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct FileReadKey {
    pub(crate) location: FileLocation,
    pub(crate) extent: FileReadExtent,
}

/// Which part of the file a read's data holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FileDataKind {
    Whole,
    /// The start of longer text.
    Start,
    DownscaledImage,
    /// No data; the preview shows nothing of this content.
    MetadataOnly,
}

#[derive(Debug)]
pub(crate) struct FileContent {
    content_type: String,
    data: FileData,
    data_kind: FileDataKind,
    size_bytes: Option<u64>,
    version: Option<String>,
}

#[derive(Debug)]
enum FileData {
    Text(Arc<SourceDocument>),
    Bytes(Vec<u8>),
}

/// A read's answer: new content, or the content the caller already holds.
#[derive(Debug)]
enum FileReadAnswer {
    Content(FileContent),
    Unchanged,
}

impl FileContent {
    fn new(content_type: String, bytes: Vec<u8>, syntax_tokens: Option<SyntaxTokens>) -> Self {
        let data = if is_text_content_type(&content_type) {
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
        Self {
            content_type,
            data,
            data_kind: FileDataKind::Whole,
            size_bytes: None,
            version: None,
        }
    }

    pub(crate) fn content_type(&self) -> &str {
        &self.content_type
    }

    pub(crate) const fn data_kind(&self) -> FileDataKind {
        self.data_kind
    }

    /// The file's size when read, which servers predating it leave out.
    pub(crate) const fn size_bytes(&self) -> Option<u64> {
        self.size_bytes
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
                is_text_content_type(&self.content_type).then(|| String::from_utf8_lossy(bytes))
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

/// Decodes a read's answer; a server that predates data kinds sends the whole file.
fn decode_read_response(response: pb::ReadFileResponse) -> Result<FileReadAnswer, RequestError> {
    let data_kind = match ReadFileDataKind::try_from(response.data_kind)
        .map_err(|_| RequestError::invalid_response())?
    {
        ReadFileDataKind::Unchanged => return Ok(FileReadAnswer::Unchanged),
        ReadFileDataKind::Unspecified | ReadFileDataKind::Whole => FileDataKind::Whole,
        ReadFileDataKind::Start => FileDataKind::Start,
        ReadFileDataKind::DownscaledImage => FileDataKind::DownscaledImage,
        ReadFileDataKind::MetadataOnly => FileDataKind::MetadataOnly,
    };
    // Highlighting is optional, so a malformed highlight still previews as plain text.
    let syntax_tokens = response.syntax_highlight.and_then(|highlight| {
        decode_syntax_highlight(&highlight, &response.data)
            .inspect_err(|error| log_error("decoding file preview syntax tokens failed", *error))
            .ok()
    });
    let content = FileContent {
        data_kind,
        size_bytes: response.size_bytes,
        version: response.version,
        ..FileContent::new(response.content_type, response.data, syntax_tokens)
    };
    Ok(FileReadAnswer::Content(content))
}

/// Earlier reads whose versions let a refetch answer unchanged without the file's bytes.
#[derive(Default)]
struct RecentReads {
    entries: VecDeque<(FileReadKey, Rc<FileContent>)>,
}

impl RecentReads {
    fn get(&self, key: &FileReadKey) -> Option<Rc<FileContent>> {
        self.entries
            .iter()
            .find(|(entry_key, _)| entry_key == key)
            .map(|(_, content)| Rc::clone(content))
    }

    fn remember(&mut self, key: FileReadKey, content: &Rc<FileContent>) {
        self.entries.retain(|(entry_key, _)| *entry_key != key);
        if content.version.is_none() || content.bytes().len() > RECENT_READS_BYTES_MAX {
            return;
        }
        self.entries.push_front((key, Rc::clone(content)));
        let mut bytes_kept = 0_usize;
        let mut kept = 0_usize;
        self.entries.retain(|(_, content)| {
            bytes_kept = bytes_kept.saturating_add(content.bytes().len());
            kept += 1;
            kept <= RECENT_READS_MAX && bytes_kept <= RECENT_READS_BYTES_MAX
        });
    }

    fn forget(&mut self, location: &FileLocation) {
        self.entries
            .retain(|(entry_key, _)| entry_key.location != *location);
    }
}

thread_local! {
    static RECENT_READS: RefCell<RecentReads> = RefCell::new(RecentReads::default());
}

pub(crate) type ReadFileResource =
    Signal<Option<Result<Rc<FileContent>, RequestError>>, LocalStorage>;

fn read_file_query() -> QueryScopeLocal<FileReadKey, Result<Rc<FileContent>, RequestError>> {
    QueryScopeLocal::new(read_file)
        .with_options(QueryOptions::new().with_stale_time(Duration::from_mins(5)))
}

pub(crate) fn use_read_file(
    location: FileLocation,
    extent: Signal<FileReadExtent>,
) -> ReadFileResource {
    let query_client = expect_context::<QueryClient>();
    let location = StoredValue::new(location);
    let key = move || FileReadKey {
        location: location.get_value(),
        extent: extent.get(),
    };
    let resource = query_client.local_resource(read_file_query(), key);
    Signal::derive_local(move || {
        resource
            .get()
            .or_else(|| query_client.get_cached_query(read_file_query(), key()))
    })
}

pub(crate) fn use_file_fetching(
    location: impl Fn() -> Option<FileLocation> + 'static,
) -> Signal<bool> {
    expect_context::<QueryClient>().subscribe_is_fetching_local(read_file_query(), move || {
        location().map(|location| FileReadKey {
            location,
            extent: FileReadExtent::Preview,
        })
    })
}

pub(crate) fn invalidate_file(query_client: QueryClient, location: &FileLocation) {
    RECENT_READS.with_borrow_mut(|reads| reads.forget(location));
    for extent in [FileReadExtent::Preview, FileReadExtent::Whole] {
        query_client.invalidate_query(
            read_file_query(),
            FileReadKey {
                location: location.clone(),
                extent,
            },
        );
    }
}

async fn read_file(key: FileReadKey) -> Result<Rc<FileContent>, RequestError> {
    let grpc_client = expect_context::<MimuxClient>();
    let (previous, preview) = RECENT_READS.with_borrow(|reads| {
        let preview = FileReadKey {
            location: key.location.clone(),
            extent: FileReadExtent::Preview,
        };
        (reads.get(&key), reads.get(&preview))
    });
    // A whole read usually follows the preview that told the file's size; the larger of two
    // reads' sizes covers a file that grew.
    let file_size_bytes = [previous.as_ref(), preview.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|content| content.size_bytes())
        .max();
    let FileLocation { host, path } = key.location.clone();
    let response = grpc_client
        .files()
        .read_file(read_file_request(
            ReadFileRequest {
                path,
                host: grpc_client
                    .gateway_machine()
                    .relative_host(host.as_ref())
                    .map(|host| host.to_string()),
                preview: key.extent.bounds(),
                version_known: previous
                    .as_ref()
                    .and_then(|content| content.version.clone()),
            },
            file_size_bytes,
        ))
        .await?
        .into_inner();
    let content = match decode_read_response(response)? {
        FileReadAnswer::Content(content) => Rc::new(content),
        FileReadAnswer::Unchanged => previous.ok_or_else(RequestError::invalid_response)?,
    };
    RECENT_READS.with_borrow_mut(|reads| reads.remember(key, &content));
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_previews_keep_the_original_utf8_bytes() {
        let bytes = "fn café() {}\r\n".as_bytes().to_vec();
        let tokens = decode_syntax_highlight(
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
                Some(mimux_models::file_preview::syntax_tokens::SyntaxTokenClass::Keyword)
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

    #[test]
    fn answers_carry_their_data_kind_and_older_servers_send_whole_files() {
        let decode = |data_kind: ReadFileDataKind| {
            decode_read_response(pb::ReadFileResponse {
                content_type: "text/plain".to_owned(),
                data: b"start".to_vec(),
                data_kind: i32::from(data_kind),
                size_bytes: Some(40),
                version: Some("v".to_owned()),
                ..pb::ReadFileResponse::default()
            })
            .unwrap()
        };

        for (data_kind, expected) in [
            (ReadFileDataKind::Unspecified, FileDataKind::Whole),
            (ReadFileDataKind::Start, FileDataKind::Start),
            (ReadFileDataKind::MetadataOnly, FileDataKind::MetadataOnly),
            (
                ReadFileDataKind::DownscaledImage,
                FileDataKind::DownscaledImage,
            ),
        ] {
            assert!(
                matches!(
                    decode(data_kind),
                    FileReadAnswer::Content(content)
                        if content.data_kind() == expected && content.size_bytes() == Some(40)
                ),
                "{data_kind:?}"
            );
        }
        assert!(matches!(
            decode(ReadFileDataKind::Unchanged),
            FileReadAnswer::Unchanged
        ));
        assert!(
            decode_read_response(pb::ReadFileResponse {
                data_kind: 99,
                ..pb::ReadFileResponse::default()
            })
            .is_err()
        );
    }

    fn versioned(bytes: usize) -> Rc<FileContent> {
        Rc::new(FileContent {
            version: Some("v".to_owned()),
            ..FileContent::new("text/plain".to_owned(), vec![b'a'; bytes], None)
        })
    }

    fn key(path: &str) -> FileReadKey {
        FileReadKey {
            location: FileLocation::local(path.to_owned()),
            extent: FileReadExtent::Preview,
        }
    }

    #[test]
    fn recent_reads_keep_versioned_content_within_their_bounds() {
        let mut reads = RecentReads::default();
        reads.remember(
            key("/unversioned"),
            &Rc::new(FileContent::new(
                "text/plain".to_owned(),
                b"a".to_vec(),
                None,
            )),
        );
        reads.remember(key("/huge"), &versioned(RECENT_READS_BYTES_MAX + 1));
        for index in 0..=RECENT_READS_MAX {
            reads.remember(key(&format!("/{index}")), &versioned(1));
        }

        assert!(reads.get(&key("/unversioned")).is_none());
        assert!(reads.get(&key("/huge")).is_none());
        assert!(reads.get(&key("/0")).is_none());
        assert!(reads.get(&key(&format!("/{RECENT_READS_MAX}"))).is_some());

        reads.forget(&FileLocation::local(format!("/{RECENT_READS_MAX}")));
        assert!(reads.get(&key(&format!("/{RECENT_READS_MAX}"))).is_none());
    }
}
