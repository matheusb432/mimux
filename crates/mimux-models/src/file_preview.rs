//! File preview rules every client applies alike: which presentation a file gets, which read
//! content types are text, syntax token ranges, and Markdown link resolution.

pub mod markdown;
pub mod syntax_tokens;

/// Text a phone preview loads before the reader asks for the whole file: tens of thousands of
/// lines, several times what a source view renders without scrolling far.
pub const PREVIEW_TEXT_BYTES_MAX: u64 = 1024 * 1024;

/// The longer edge a phone preview receives images at: the iPhone 11's 1792 px screen and most
/// phones' screens at native resolution, so only zooming in asks for the original.
pub const PREVIEW_IMAGE_EDGE_PIXELS_MAX: u32 = 2048;

/// How a client presents a file, chosen from its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePreviewKind {
    Image,
    Audio,
    /// Offers rendered and source modes.
    Document(DocumentFormat),
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentFormat {
    Html,
    Markdown,
}

impl FilePreviewKind {
    #[must_use]
    pub fn from_path(path: &str) -> Self {
        let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
        match extension.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif" => Self::Image,
            _ if audio_content_type(path).is_some() => Self::Audio,
            "html" | "htm" => Self::Document(DocumentFormat::Html),
            "md" | "markdown" => Self::Document(DocumentFormat::Markdown),
            _ => Self::Text,
        }
    }
}

/// The content type an audio file plays as, chosen from its name; `None` for other files.
#[must_use]
pub fn audio_content_type(path: &str) -> Option<&'static str> {
    match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "mp3" => Some("audio/mpeg"),
        "m4a" => Some("audio/mp4"),
        "aac" => Some("audio/aac"),
        "wav" => Some("audio/wav"),
        "flac" => Some("audio/flac"),
        "ogg" | "oga" => Some("audio/ogg"),
        "opus" => Some("audio/ogg; codecs=opus"),
        "weba" => Some("audio/webm"),
        _ => None,
    }
}

/// Whether a read file's content type, parameters included, describes text a source preview shows.
#[must_use]
pub fn is_text_content_type(content_type: &str) -> bool {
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
    fn preview_kinds_match_extensions_case_insensitively() {
        for (path, kind) in [
            ("/x/shot.PNG", FilePreviewKind::Image),
            ("/x/pic.jpeg", FilePreviewKind::Image),
            ("/x/chime.OGG", FilePreviewKind::Audio),
            ("/x/voice.opus", FilePreviewKind::Audio),
            ("/x/song.mp3", FilePreviewKind::Audio),
            (
                "/x/report.HTM",
                FilePreviewKind::Document(DocumentFormat::Html),
            ),
            (
                "/x/report.html",
                FilePreviewKind::Document(DocumentFormat::Html),
            ),
            (
                "/x/README.md",
                FilePreviewKind::Document(DocumentFormat::Markdown),
            ),
            (
                "/x/notes.Markdown",
                FilePreviewKind::Document(DocumentFormat::Markdown),
            ),
            ("/x/report.xhtml", FilePreviewKind::Text),
            ("/x/Makefile", FilePreviewKind::Text),
        ] {
            assert_eq!(FilePreviewKind::from_path(path), kind, "{path}");
        }
    }

    #[test]
    fn text_content_covers_text_json_xml_and_charset_params() {
        assert!(is_text_content_type("text/plain; charset=utf-8"));
        assert!(is_text_content_type("text/markdown"));
        assert!(is_text_content_type("application/json"));
        assert!(is_text_content_type("image/svg+xml"));
        assert!(!is_text_content_type("application/octet-stream"));
        assert!(!is_text_content_type("image/png"));
        assert!(!is_text_content_type("application/pdf"));
    }
}
