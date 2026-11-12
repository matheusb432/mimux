//! Previews of files the viewer opens: how a file [`SessionFiles`] read shows, decided as the
//! browser preview decides it, so the GTK main thread only draws the result.
//!
//! [`SessionFiles`]: crate::session_files::SessionFiles

pub mod markdown;

use std::ops::Range;

use bytes::Bytes;
use mimux_models::{
    file_preview::{
        DocumentFormat, FilePreviewKind, is_text_content_type,
        markdown::MARKDOWN_RENDERED_BYTES_MAX,
        syntax_tokens::{SyntaxTokenClass, SyntaxTokens},
    },
    files::AbsoluteFilePath,
};
use mimux_wire::{decode_syntax_highlight, pb};

use self::markdown::MarkdownDocument;

/// Bounds the text a preview shows, since a text view lays out all of it; longer files show
/// their beginning.
pub const PREVIEW_TEXT_BYTES_MAX: usize = 2 * 1024 * 1024;

/// Bounds the bytes of one shown row, as the browser's source view bounds its rows: a text view
/// lays out each line as one paragraph, so a longer line continues on rows of its own.
pub const PREVIEW_ROW_BYTES_MAX: usize = 16 * 1024;

/// Shown in place of U+0000, which a text view's buffer refuses.
const NUL_SUBSTITUTE: &str = "\u{2400}";
const ROW_BREAK: &str = "\n";

/// What a read sends for a preview: text up to the shown bound, which the server marks as the
/// file's start when the file continues, and images whole. Archives, audio, and other content
/// arrive without data.
pub(crate) const READ_PREVIEW_BOUNDS: pb::ReadFilePreviewBounds = pb::ReadFilePreviewBounds {
    text_bytes_max: PREVIEW_TEXT_BYTES_MAX as u64,
    image_edge_pixels_max: 0,
};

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

/// Text with its syntax tokens, shown up to [`PREVIEW_TEXT_BYTES_MAX`] in rows of at most
/// [`PREVIEW_ROW_BYTES_MAX`].
#[derive(Debug)]
pub struct HighlightedText {
    text: String,
    tokens: SyntaxTokens,
    shown_bytes: usize,
    /// Where shown lines longer than a row continue on a new row, in order.
    row_breaks: Vec<usize>,
    truncated: bool,
}

/// The shown text whole, with the character ranges its syntax classes color, in order, so a text
/// view takes the text in one insertion and its colors after.
#[derive(Debug, Eq, PartialEq)]
pub struct ShownText {
    pub text: String,
    pub classes: Vec<(Range<usize>, SyntaxTokenClass)>,
}

impl ShownText {
    /// Colors `chars`, which follow every range colored so far, extending the last range when it
    /// has `class` and ends where `chars` starts.
    fn color(&mut self, chars: Range<usize>, class: SyntaxTokenClass) {
        match self.classes.last_mut() {
            Some((range, last)) if *last == class && range.end == chars.start => {
                range.end = chars.end;
            }
            _ => self.classes.push((chars, class)),
        }
    }
}

/// How much of a file a read brought.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReadExtent {
    /// The whole file, which servers that predate data kinds always send.
    Whole,
    /// The file's start; the file continues past it.
    Start,
}

#[derive(Debug)]
pub struct MarkdownPreview {
    source: HighlightedText,
    rendered: Option<MarkdownDocument>,
}

impl FilePreview {
    /// Chooses the presentation from the path's extension, then checks that the read content
    /// supports it, as the browser preview does.
    pub(crate) fn from_response(path: AbsoluteFilePath, response: pb::ReadFileResponse) -> Self {
        let extent = match response.data_kind() {
            pb::ReadFileDataKind::Start => ReadExtent::Start,
            _ => ReadExtent::Whole,
        };
        let pb::ReadFileResponse {
            content_type,
            data,
            syntax_highlight,
            size_bytes,
            ..
        } = response;
        let byte_length = size_bytes
            .and_then(|size_bytes| usize::try_from(size_bytes).ok())
            .unwrap_or(data.len());
        let content = match FilePreviewKind::from_path(path.as_str()) {
            FilePreviewKind::Image => FilePreviewContent::Image(Bytes::from(data)),
            FilePreviewKind::Audio => FilePreviewContent::Unsupported,
            FilePreviewKind::Document(DocumentFormat::Markdown) => {
                HighlightedText::from_read(&content_type, data, syntax_highlight.as_ref(), extent)
                    .map_or(FilePreviewContent::Unsupported, |source| {
                        FilePreviewContent::Markdown(MarkdownPreview::new(source, path.as_str()))
                    })
            }
            FilePreviewKind::Document(DocumentFormat::Html) | FilePreviewKind::Text => {
                HighlightedText::from_read(&content_type, data, syntax_highlight.as_ref(), extent)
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
        extent: ReadExtent,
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
        Some(Self::new(text, tokens, extent))
    }

    /// `tokens` must have been validated against `text`.
    fn new(text: String, tokens: SyntaxTokens, extent: ReadExtent) -> Self {
        let shown_bytes = shown_byte_end(&text, PREVIEW_TEXT_BYTES_MAX, extent);
        let row_breaks = row_breaks(&text[..shown_bytes], PREVIEW_ROW_BYTES_MAX);
        Self {
            truncated: shown_bytes < text.len() || extent == ReadExtent::Start,
            text,
            tokens,
            shown_bytes,
            row_breaks,
        }
    }

    /// The shown text in consecutive pieces, each with its syntax class or none. A line longer
    /// than a row continues after a line break of its own, and U+2400 stands for each U+0000.
    pub fn segments(&self) -> impl Iterator<Item = (&str, Option<SyntaxTokenClass>)> {
        ShownPieces {
            text: &self.text,
            segments: self.tokens.segments(0..self.shown_bytes),
            current: None,
            row_breaks: &self.row_breaks,
        }
    }

    /// The pieces [`Self::segments`] yields, joined, with the character ranges of their classes;
    /// neighboring pieces of one class share a range.
    #[must_use]
    pub fn shown(&self) -> ShownText {
        let mut shown = ShownText {
            text: String::with_capacity(self.shown_bytes + self.row_breaks.len()),
            classes: Vec::new(),
        };
        let mut chars = 0;
        for (piece, class) in self.segments() {
            let piece_chars = piece.chars().count();
            if let Some(class) = class {
                shown.color(chars..chars + piece_chars, class);
            }
            shown.text.push_str(piece);
            chars += piece_chars;
        }
        shown
    }

    /// Whether the file continues past what [`Self::segments`] shows.
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncated
    }
}

/// Ends shown text within `bytes_max` when the text is longer or the file continues past it:
/// after the last whole line, unless that line ends more than a row before the cut, so a long
/// last line still shows its start.
fn shown_byte_end(text: &str, bytes_max: usize, extent: ReadExtent) -> usize {
    if text.len() <= bytes_max && extent == ReadExtent::Whole {
        return text.len();
    }
    let end = text.floor_char_boundary(bytes_max);
    let last_row_start = end.saturating_sub(PREVIEW_ROW_BYTES_MAX);
    // A newline byte is never part of a longer UTF-8 sequence, so the cut stays on a boundary.
    text.as_bytes()[last_row_start..end]
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(end, |newline| last_row_start + newline + 1)
}

/// Where `text`'s lines longer than `row_bytes_max` continue on a new row, at character
/// boundaries; `row_bytes_max` must hold the longest UTF-8 character.
fn row_breaks(text: &str, row_bytes_max: usize) -> Vec<usize> {
    let mut breaks = Vec::new();
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let line_end = line_start + line.strip_suffix('\n').unwrap_or(line).len();
        let mut row_start = line_start;
        while line_end - row_start > row_bytes_max {
            row_start = text.floor_char_boundary(row_start + row_bytes_max);
            breaks.push(row_start);
        }
        line_start += line.len();
    }
    breaks
}

/// The shown text's syntax segments, split where rows break and around each U+0000.
struct ShownPieces<'a, S> {
    text: &'a str,
    segments: S,
    current: Option<(Range<usize>, Option<SyntaxTokenClass>)>,
    /// The row breaks not yet passed, none before the current segment's start.
    row_breaks: &'a [usize],
}

impl<'a, S> Iterator for ShownPieces<'a, S>
where
    S: Iterator<Item = (Range<usize>, Option<SyntaxTokenClass>)>,
{
    type Item = (&'a str, Option<SyntaxTokenClass>);

    fn next(&mut self) -> Option<Self::Item> {
        let (range, class) = loop {
            match &mut self.current {
                Some((range, class)) if range.start < range.end => break (range, *class),
                _ => self.current = Some(self.segments.next()?),
            }
        };
        if let Some((&row_break, later)) = self.row_breaks.split_first()
            && row_break == range.start
        {
            self.row_breaks = later;
            return Some((ROW_BREAK, class));
        }
        let mut end = range.end;
        if let Some(&row_break) = self.row_breaks.first() {
            end = end.min(row_break);
        }
        let bytes = &self.text.as_bytes()[range.start..end];
        let piece = match bytes.iter().position(|&byte| byte == 0) {
            Some(0) => {
                range.start += 1;
                return Some((NUL_SUBSTITUTE, class));
            }
            Some(nul) => &self.text[range.start..range.start + nul],
            None => &self.text[range.start..end],
        };
        range.start += piece.len();
        Some((piece, class))
    }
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
            ..pb::ReadFileResponse::default()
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
        let whole = ReadExtent::Whole;
        assert_eq!(
            shown_byte_end("one\ntwo\nthree", 9, whole),
            "one\ntwo\n".len()
        );
        assert_eq!(shown_byte_end("one\ntwo", 7, whole), 7);
        assert_eq!(shown_byte_end("éééé", 3, whole), 2);
        assert_eq!(shown_byte_end("abc", 2, whole), 2);
        assert_eq!(
            shown_byte_end("one\ntwo", 64, ReadExtent::Start),
            "one\n".len()
        );

        let line = "line of invented text\n";
        let text = HighlightedText::new(
            line.repeat(PREVIEW_TEXT_BYTES_MAX / line.len() + 1),
            SyntaxTokens::default(),
            whole,
        );
        assert!(text.is_truncated());
        assert!(shown(&text).ends_with(line));
        assert!(shown(&text).len() <= PREVIEW_TEXT_BYTES_MAX);
    }

    #[test]
    fn a_read_of_the_files_start_shows_the_notice_whatever_its_length() {
        let start = |data: &[u8], data_kind: pb::ReadFileDataKind| {
            let mut response = response("text/plain", data);
            response.data_kind = data_kind.into();
            let preview = preview("/x/log.txt", response);
            text(&preview).map(HighlightedText::is_truncated)
        };
        // The server cuts the file's start back to a whole character, so it can arrive shorter
        // than the bound.
        let characters = "€".repeat(PREVIEW_TEXT_BYTES_MAX / "€".len());
        assert!(characters.len() < PREVIEW_TEXT_BYTES_MAX);
        assert_eq!(
            start(characters.as_bytes(), pb::ReadFileDataKind::Start),
            Some(true)
        );
        assert_eq!(start(b"whole\n", pb::ReadFileDataKind::Whole), Some(false));
        assert_eq!(
            start(b"whole\n", pb::ReadFileDataKind::Unspecified),
            Some(false)
        );
    }

    #[test]
    fn a_long_last_line_shows_its_start_instead_of_only_the_lines_before_it() {
        let text = format!("banner\n{}", "x".repeat(PREVIEW_TEXT_BYTES_MAX));
        assert_eq!(
            shown_byte_end(&text, PREVIEW_TEXT_BYTES_MAX, ReadExtent::Start),
            PREVIEW_TEXT_BYTES_MAX
        );
        let near_end = format!(
            "{}\n{}",
            "x".repeat(PREVIEW_TEXT_BYTES_MAX - 10),
            "y".repeat(20)
        );
        assert_eq!(
            shown_byte_end(&near_end, PREVIEW_TEXT_BYTES_MAX, ReadExtent::Whole),
            PREVIEW_TEXT_BYTES_MAX - 9
        );
    }

    #[test]
    fn lines_longer_than_a_row_continue_on_rows_of_their_own() {
        let row = PREVIEW_ROW_BYTES_MAX;
        let long = format!("{}\nshort\n", "a".repeat(2 * row + 5));
        let text = HighlightedText::new(long, SyntaxTokens::default(), ReadExtent::Whole);
        assert_eq!(
            shown(&text),
            format!(
                "{}\n{}\n{}\nshort\n",
                "a".repeat(row),
                "a".repeat(row),
                "aaaaa"
            )
        );

        // Two-byte characters after one byte end at odd offsets, so rows end a byte early.
        let wide = format!("a{}", "é".repeat(row));
        assert_eq!(row_breaks(&wide, row), [row - 1, 2 * row - 1]);
        assert_eq!(row_breaks(&"a".repeat(row), row), [] as [usize; 0]);
    }

    #[test]
    fn rows_keep_the_class_of_a_token_they_split() {
        let source = format!("\"{}\"", "s".repeat(PREVIEW_ROW_BYTES_MAX));
        let mut response = response("text/x-rust", source.as_bytes());
        response.syntax_highlight = Some(pb::SyntaxHighlight {
            token_byte_gaps: vec![0],
            token_byte_lengths: vec![u32::try_from(source.len()).unwrap()],
            token_classes: vec![i32::from(pb::SyntaxTokenClass::String)],
        });
        let preview = preview("/x/main.rs", response);
        let classes: Vec<_> = text(&preview)
            .unwrap()
            .segments()
            .map(|(piece, class)| (piece.len(), class))
            .collect();
        let string = Some(SyntaxTokenClass::String);
        assert_eq!(
            classes,
            [(PREVIEW_ROW_BYTES_MAX, string), (1, string), (2, string)]
        );
    }

    #[test]
    fn shown_text_joins_the_pieces_and_counts_class_ranges_in_characters() {
        let source = format!("é\"{}\" x", "s".repeat(PREVIEW_ROW_BYTES_MAX));
        let mut response = response("text/x-rust", source.as_bytes());
        let string_bytes = u32::try_from(PREVIEW_ROW_BYTES_MAX + 2).unwrap();
        response.syntax_highlight = Some(pb::SyntaxHighlight {
            token_byte_gaps: vec![2, 1],
            token_byte_lengths: vec![string_bytes, 1],
            token_classes: vec![
                i32::from(pb::SyntaxTokenClass::String),
                i32::from(pb::SyntaxTokenClass::Variable),
            ],
        });
        let preview = preview("/x/main.rs", response);
        let text = text(&preview).unwrap();

        let joined = text.shown();

        assert_eq!(joined.text, shown(text));
        // The row break inside the string keeps one range; ranges count `é` as one character.
        let string_chars = PREVIEW_ROW_BYTES_MAX + 3;
        assert_eq!(
            joined.classes,
            [
                (1..1 + string_chars, SyntaxTokenClass::String),
                (
                    2 + string_chars..3 + string_chars,
                    SyntaxTokenClass::Variable
                ),
            ]
        );
    }

    #[test]
    fn nul_characters_show_as_their_symbol() {
        let preview = preview("/x/notes.txt", response("text/plain", b"\0a\0\0b\0"));
        assert_eq!(
            text(&preview).map(shown).as_deref(),
            Some("\u{2400}a\u{2400}\u{2400}b\u{2400}")
        );
    }
}
