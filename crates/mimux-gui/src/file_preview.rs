//! Previews of files the viewer opens, such as a session's recent files: [`FilePreviewReader`]
//! reads a file through the server's file service on the window's runtime and decides how it
//! shows, as the browser preview does, so the GTK main thread only draws the result.

pub mod markdown;

use std::future::Future;

use bytes::Bytes;
use mimux_client::{MimuxClient, RpcError, request};
use mimux_models::{
    file_preview::{
        DocumentFormat, FilePreviewKind, is_text_content_type,
        markdown::MARKDOWN_RENDERED_BYTES_MAX,
        syntax_tokens::{SyntaxTokenClass, SyntaxTokens},
    },
    files::AbsoluteFilePath,
};
use mimux_wire::{decode_syntax_highlight, pb};
use tokio_util::task::AbortOnDropHandle;

use self::markdown::MarkdownDocument;

/// Bounds the text a preview shows, since a text view lays out all of it; longer files show
/// their beginning.
pub const PREVIEW_TEXT_BYTES_MAX: usize = 2 * 1024 * 1024;

/// One file and how the viewer shows it.
#[derive(Debug)]
pub struct FilePreview {
    path: AbsoluteFilePath,
    byte_length: usize,
    content: FilePreviewContent,
}

#[derive(Debug)]
pub enum FilePreviewContent {
    /// Highlighted source text; HTML shows this way too.
    Text(HighlightedText),
    /// Markdown, shown rendered or as source.
    Markdown(MarkdownPreview),
    /// Encoded image bytes, which the viewer decodes.
    Image(Bytes),
    /// No preview; the viewer offers the file's default application and its path instead.
    Unsupported,
}

/// Text with its syntax tokens, shown up to [`PREVIEW_TEXT_BYTES_MAX`].
#[derive(Debug)]
pub struct HighlightedText {
    text: String,
    tokens: SyntaxTokens,
    shown_bytes: usize,
}

#[derive(Debug)]
pub struct MarkdownPreview {
    source: HighlightedText,
    rendered: Option<MarkdownDocument>,
}

/// Reads previews through one authenticated client on the window's runtime.
#[derive(Clone)]
pub struct FilePreviewReader {
    client: MimuxClient,
    runtime: tokio::runtime::Handle,
}

#[derive(Debug, thiserror::Error)]
pub enum ReadFilePreviewError {
    #[error("the file no longer exists")]
    NotFound,
    #[error("reading the file was denied")]
    AccessDenied,
    #[error("the path is not a file")]
    NotFile,
    #[error("the file is too large to preview")]
    TooLarge,
    #[error("reading the file failed: {0}")]
    Rpc(RpcError),
    #[error("the background runtime stopped before reading the file")]
    Stopped,
}

impl FilePreviewReader {
    #[must_use]
    pub const fn new(client: MimuxClient, runtime: tokio::runtime::Handle) -> Self {
        Self { client, runtime }
    }

    /// Reads and prepares `path` on the runtime, so awaiting the result on the GTK main thread
    /// leaves it free; the request's own deadline bounds the wait. Dropping the future cancels
    /// the background read when a panel closes or selects another file.
    pub fn read(
        &self,
        path: AbsoluteFilePath,
    ) -> impl Future<Output = Result<FilePreview, ReadFilePreviewError>> + 'static {
        let client = self.client.clone();
        let read = AbortOnDropHandle::new(self.runtime.spawn(async move {
            let response = client
                .files()
                .read_file(request(pb::ReadFileRequest {
                    path: path.as_str().to_owned(),
                }))
                .await
                .map_err(|status| ReadFilePreviewError::from(RpcError::from(status)))?
                .into_inner();
            Ok(FilePreview::from_response(path, response))
        }));
        async move { read.await.map_err(|_| ReadFilePreviewError::Stopped)? }
    }
}

impl From<RpcError> for ReadFilePreviewError {
    fn from(error: RpcError) -> Self {
        match error.reason() {
            Some(pb::ErrorReason::NotFound) => Self::NotFound,
            Some(pb::ErrorReason::AccessDenied) => Self::AccessDenied,
            Some(pb::ErrorReason::NotFile) => Self::NotFile,
            Some(pb::ErrorReason::FileTooLarge) => Self::TooLarge,
            _ => Self::Rpc(error),
        }
    }
}

impl FilePreview {
    /// Chooses the presentation from the path's extension, then checks that the read content
    /// supports it, as the browser preview does.
    fn from_response(path: AbsoluteFilePath, response: pb::ReadFileResponse) -> Self {
        let pb::ReadFileResponse {
            content_type,
            data,
            syntax_highlight,
        } = response;
        let byte_length = data.len();
        let content = match FilePreviewKind::from_path(path.as_str()) {
            FilePreviewKind::Image => FilePreviewContent::Image(Bytes::from(data)),
            FilePreviewKind::Audio => FilePreviewContent::Unsupported,
            FilePreviewKind::Document(DocumentFormat::Markdown) => {
                HighlightedText::from_read(&content_type, data, syntax_highlight.as_ref()).map_or(
                    FilePreviewContent::Unsupported,
                    |source| {
                        FilePreviewContent::Markdown(MarkdownPreview::new(source, path.as_str()))
                    },
                )
            }
            FilePreviewKind::Document(DocumentFormat::Html) | FilePreviewKind::Text => {
                HighlightedText::from_read(&content_type, data, syntax_highlight.as_ref())
                    .map_or(FilePreviewContent::Unsupported, FilePreviewContent::Text)
            }
        };
        Self {
            path,
            byte_length,
            content,
        }
    }

    #[must_use]
    pub const fn path(&self) -> &AbsoluteFilePath {
        &self.path
    }

    #[must_use]
    pub const fn content(&self) -> &FilePreviewContent {
        &self.content
    }

    /// The original file's byte length, including text beyond the shown preview.
    #[must_use]
    pub const fn byte_length(&self) -> usize {
        self.byte_length
    }
}

impl HighlightedText {
    /// Previews text content, lossily when it is not UTF-8; `None` for other content.
    fn from_read(
        content_type: &str,
        data: Vec<u8>,
        highlight: Option<&pb::SyntaxHighlight>,
    ) -> Option<Self> {
        if !is_text_content_type(content_type) {
            return None;
        }
        // Highlighting is optional, so a malformed highlight still previews as plain text.
        let tokens = highlight
            .and_then(|highlight| {
                decode_syntax_highlight(highlight, &data)
                    .inspect_err(|error| {
                        tracing::warn!(%error, "decoding file preview syntax tokens failed");
                    })
                    .ok()
            })
            .unwrap_or_default();
        let text = String::from_utf8(data)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
        Some(Self::new(text, tokens))
    }

    /// `tokens` must have been validated against `text`.
    fn new(text: String, tokens: SyntaxTokens) -> Self {
        let shown_bytes = shown_byte_end(&text, PREVIEW_TEXT_BYTES_MAX);
        Self {
            text,
            tokens,
            shown_bytes,
        }
    }

    /// The shown text in consecutive pieces, each with its syntax class or none.
    pub fn segments(&self) -> impl Iterator<Item = (&str, Option<SyntaxTokenClass>)> {
        self.tokens
            .segments(0..self.shown_bytes)
            .map(|(byte_range, class)| (&self.text[byte_range], class))
    }

    /// Whether the text continues past what [`Self::segments`] shows.
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.shown_bytes < self.text.len()
    }
}

/// Ends shown text after the last whole line within `bytes_max`, or at a character boundary when
/// that line is longer.
fn shown_byte_end(text: &str, bytes_max: usize) -> usize {
    if text.len() <= bytes_max {
        return text.len();
    }
    let mut end = bytes_max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].rfind('\n').map_or(end, |newline| newline + 1)
}

impl MarkdownPreview {
    fn new(source: HighlightedText, document_path: &str) -> Self {
        let rendered = (source.text.len() <= MARKDOWN_RENDERED_BYTES_MAX)
            .then(|| MarkdownDocument::render(&source.text, &source.tokens, document_path));
        Self { source, rendered }
    }

    #[must_use]
    pub const fn source(&self) -> &HighlightedText {
        &self.source
    }

    /// `None` when the document is too large to render, so it shows only as source.
    #[must_use]
    pub const fn rendered(&self) -> Option<&MarkdownDocument> {
        self.rendered.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(path: &str) -> AbsoluteFilePath {
        AbsoluteFilePath::try_new(path.to_owned()).unwrap()
    }

    fn response(content_type: &str, data: &[u8]) -> pb::ReadFileResponse {
        pb::ReadFileResponse {
            content_type: content_type.to_owned(),
            data: data.to_vec(),
            syntax_highlight: None,
        }
    }

    fn preview(file: &str, response: pb::ReadFileResponse) -> FilePreviewContent {
        FilePreview::from_response(path(file), response).content
    }

    fn shown(text: &HighlightedText) -> String {
        text.segments().map(|(text, _)| text).collect()
    }

    fn text(content: &FilePreviewContent) -> Option<&HighlightedText> {
        match content {
            FilePreviewContent::Text(text) => Some(text),
            _ => None,
        }
    }

    fn markdown(content: &FilePreviewContent) -> Option<&MarkdownPreview> {
        match content {
            FilePreviewContent::Markdown(markdown) => Some(markdown),
            _ => None,
        }
    }

    #[test]
    fn extensions_choose_the_presentation_and_content_types_confirm_text() {
        let shown_text = |content: FilePreviewContent| text(&content).map(shown);
        assert_eq!(
            shown_text(preview("/x/page.html", response("text/html", b"<p>hi</p>"))).as_deref(),
            Some("<p>hi</p>")
        );
        assert_eq!(
            shown_text(preview("/x/Makefile", response("text/plain", b"all:\n"))).as_deref(),
            Some("all:\n")
        );
        assert_eq!(
            shown_text(preview("/x/log.txt", response("text/plain", b"a\xffb"))).as_deref(),
            Some("a\u{fffd}b")
        );
        assert!(matches!(
            preview("/x/shot.PNG", response("image/png", b"\x89PNG")),
            FilePreviewContent::Image(bytes) if bytes.as_ref() == b"\x89PNG"
        ));
        for (file, content_type) in [
            ("/x/song.mp3", "audio/mpeg"),
            ("/x/tool", "application/octet-stream"),
            ("/x/notes.md", "application/octet-stream"),
        ] {
            assert!(
                matches!(
                    preview(file, response(content_type, b"bytes")),
                    FilePreviewContent::Unsupported
                ),
                "{file}"
            );
        }
    }

    #[test]
    fn text_takes_valid_highlighting_and_ignores_malformed_highlighting() {
        let highlighted = |tokens: &[(u32, u32)]| {
            let mut response = response("text/x-rust", b"fn main() {}");
            response.syntax_highlight = Some(pb::SyntaxHighlight {
                token_byte_gaps: tokens.iter().map(|token| token.0).collect(),
                token_byte_lengths: tokens.iter().map(|token| token.1).collect(),
                token_classes: vec![i32::from(pb::SyntaxTokenClass::Keyword); tokens.len()],
            });
            text(&preview("/x/main.rs", response))
                .unwrap()
                .segments()
                .map(|(text, class)| (text.to_owned(), class))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            highlighted(&[(0, 2)]),
            [
                ("fn".to_owned(), Some(SyntaxTokenClass::Keyword)),
                (" main() {}".to_owned(), None),
            ]
        );
        assert_eq!(highlighted(&[(0, 64)]), [("fn main() {}".to_owned(), None)]);
    }

    #[test]
    fn markdown_renders_within_the_shared_bound_and_otherwise_shows_only_source() {
        let small = preview("/docs/notes.md", response("text/markdown", b"# Notes\n"));
        let small = markdown(&small).unwrap();
        assert_eq!(shown(small.source()), "# Notes\n");
        assert_eq!(
            small
                .rendered()
                .map(|document| document.runs()[0].text.as_str()),
            Some("Notes\n")
        );

        let large = "x".repeat(MARKDOWN_RENDERED_BYTES_MAX + 1);
        let large = preview(
            "/docs/large.markdown",
            response("text/markdown", large.as_bytes()),
        );
        assert!(markdown(&large).unwrap().rendered().is_none());
    }

    #[test]
    fn long_text_shows_whole_lines_up_to_the_bound() {
        assert_eq!(shown_byte_end("one\ntwo\nthree", 9), "one\ntwo\n".len());
        assert_eq!(shown_byte_end("one\ntwo", 7), 7);
        assert_eq!(shown_byte_end("éééé", 3), 2);
        assert_eq!(shown_byte_end("abc", 2), 2);

        let line = "line of invented text\n";
        let text = HighlightedText::new(
            line.repeat(PREVIEW_TEXT_BYTES_MAX / line.len() + 1),
            SyntaxTokens::default(),
        );
        assert!(text.is_truncated());
        assert!(shown(&text).ends_with(line));
        assert!(shown(&text).len() <= PREVIEW_TEXT_BYTES_MAX);
    }
}
