//! Markdown preview rules: the rendering bound, where links and images lead, and the anchors
//! in-document links scroll to.
//!
//! Local references resolve against the document path, so a client opens them in its own viewer
//! rather than navigating to them.

use std::collections::HashMap;

use percent_encoding::percent_decode_str;
use url::Url;

use crate::host_path;

/// Larger documents preview only as source, because rendering them would be too heavy for a phone.
pub const MARKDOWN_RENDERED_BYTES_MAX: usize = 512 * 1024;

const LINK_SCHEMES: [&str; 3] = ["http", "https", "mailto"];
const IMAGE_SCHEMES: [&str; 2] = ["http", "https"];

/// A link destination a preview can follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownLink {
    /// Opens outside the preview.
    Web(Url),
    /// Scrolls to a heading or footnote in the same document.
    Anchor(String),
    /// An absolute host path the preview opens in its viewer.
    File(String),
}

impl MarkdownLink {
    /// Resolves a link's destination; `None` for destinations a preview cannot follow, such as
    /// script URLs and root-relative or network-path references.
    #[must_use]
    pub fn parse(destination: &str, document_path: &str) -> Option<Self> {
        match destination.strip_prefix('#') {
            Some("") => None,
            Some(fragment) => Some(Self::Anchor(fragment.to_owned())),
            None => Self::parse_web(destination)
                .map(Self::Web)
                .or_else(|| resolve_relative_file(document_path, destination).map(Self::File)),
        }
    }

    /// Resolves a link's destination in a document without a location, such as a task body,
    /// where only web destinations lead anywhere; `None` for every other destination.
    #[must_use]
    pub fn parse_web(destination: &str) -> Option<Url> {
        absolute_url(destination, &LINK_SCHEMES)
    }

    /// The destination of an email autolink such as `<me@example.com>`.
    #[must_use]
    pub fn email(address: &str) -> Option<Self> {
        Self::parse_email(address).map(Self::Web)
    }

    /// The `mailto:` URL of an email autolink's address.
    #[must_use]
    pub fn parse_email(address: &str) -> Option<Url> {
        Url::parse(&format!("mailto:{address}")).ok()
    }
}

/// Where a Markdown image loads from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownImageSource {
    Web(Url),
    /// An absolute host path read like any previewed file.
    File(String),
}

impl MarkdownImageSource {
    /// Resolves an image's destination; `None` for sources a preview must not load.
    #[must_use]
    pub fn parse(destination: &str, document_path: &str) -> Option<Self> {
        Self::parse_web(destination)
            .map(Self::Web)
            .or_else(|| resolve_relative_file(document_path, destination).map(Self::File))
    }

    /// Resolves an image's destination in a document without a location, such as a task body,
    /// where only web sources load; `None` for every other destination.
    #[must_use]
    pub fn parse_web(destination: &str) -> Option<Url> {
        absolute_url(destination, &IMAGE_SCHEMES)
    }
}

/// A client that cannot show an image inline can follow its source instead.
impl From<MarkdownImageSource> for MarkdownLink {
    fn from(source: MarkdownImageSource) -> Self {
        match source {
            MarkdownImageSource::Web(url) => Self::Web(url),
            MarkdownImageSource::File(path) => Self::File(path),
        }
    }
}

/// The anchor a footnote definition provides and its references scroll to.
#[must_use]
pub fn footnote_anchor(name: &str) -> String {
    format!("footnote-{name}")
}

/// Assigns GitHub-compatible heading anchors in document order, numbering repeats.
#[derive(Debug, Default)]
pub struct HeadingSlugs {
    occurrences: HashMap<String, usize>,
}

impl HeadingSlugs {
    pub fn claim(&mut self, heading_text: &str) -> String {
        let base = heading_slug(heading_text);
        let mut slug = base.clone();
        while self.occurrences.contains_key(&slug) {
            let count = self.occurrences.entry(base.clone()).or_default();
            *count += 1;
            slug = format!("{base}-{count}");
        }
        self.occurrences.insert(slug.clone(), 0);
        slug
    }
}

/// Lowercases, keeps letters, digits, `-`, and `_`, and turns spaces into `-`.
fn heading_slug(heading_text: &str) -> String {
    heading_text
        .to_lowercase()
        .chars()
        .filter_map(|character| match character {
            ' ' => Some('-'),
            '-' | '_' => Some(character),
            _ if character.is_alphanumeric() => Some(character),
            _ => None,
        })
        .collect()
}

/// Accepts only absolute URLs, since relative ones would resolve against the client rather than
/// the file.
fn absolute_url(destination: &str, schemes: &[&str]) -> Option<Url> {
    Url::parse(destination)
        .ok()
        .filter(|url| schemes.contains(&url.scheme()))
}

/// URL queries and fragments are not part of a filesystem name. Decode only the reference: the
/// document path is already a literal filesystem path.
fn resolve_relative_file(document_path: &str, destination: &str) -> Option<String> {
    let path = destination.split(['?', '#']).next()?;
    if path.is_empty() || path.split('/').next()?.contains(':') {
        return None;
    }
    let path = percent_decode_str(path).decode_utf8().ok()?;
    if path.starts_with('/') || path.contains(['\\', '\0']) {
        return None;
    }
    let root = host_path::root(document_path)?;
    let (directory, _) = document_path[root.len()..]
        .rsplit_once('/')
        .unwrap_or_default();
    let mut segments: Vec<_> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            _ => segments.push(segment),
        }
    }
    Some(format!("{root}{}", segments.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_references_resolve_url_paths_against_literal_document_directories() {
        for (reference, expected) in [
            ("./shot.png", "/docs/100% ready/shot.png"),
            ("../guide.md#setup", "/docs/guide.md"),
            (
                "sub/../guide.md?download=1#setup",
                "/docs/100% ready/guide.md",
            ),
            ("a%20b%23c%3Fd%25+é.png", "/docs/100% ready/a b#c?d%+é.png"),
            ("../../../guide.md", "/guide.md"),
        ] {
            assert_eq!(
                resolve_relative_file("/docs/100% ready/index.md", reference).as_deref(),
                Some(expected),
                "{reference}"
            );
        }
        for (reference, expected) in [
            ("shot.png", "C:/docs/shot.png"),
            ("../../../guide.md", "C:/guide.md"),
        ] {
            assert_eq!(
                resolve_relative_file("C:/docs/index.md", reference).as_deref(),
                Some(expected),
                "{reference}"
            );
        }
        for reference in [
            "",
            "#heading",
            "?query",
            "/root.png",
            "//host/a",
            "https://x.dev/a",
            "javascript:alert(1)",
            "data:image/png;base64,AA==",
            "file:///a",
            "blob:abc",
            "\\host\\a",
            "%2Froot.png",
            "a%00.png",
            "%FF.png",
        ] {
            assert_eq!(
                resolve_relative_file("/docs/index.md", reference),
                None,
                "{reference}"
            );
        }
    }

    #[test]
    fn links_follow_web_anchors_and_local_files_but_not_scripts() {
        let parse = |destination| MarkdownLink::parse(destination, "/docs/index.md");

        assert_eq!(parse("JaVaScRiPt:alert(1)"), None);
        assert_eq!(parse("#"), None);
        assert_eq!(
            parse("docs/setup.md"),
            Some(MarkdownLink::File("/docs/docs/setup.md".to_owned()))
        );
        assert_eq!(
            parse("#setup"),
            Some(MarkdownLink::Anchor("setup".to_owned()))
        );
        assert_eq!(
            parse("https://x.dev/a"),
            Some(MarkdownLink::Web(Url::parse("https://x.dev/a").unwrap()))
        );
        assert_eq!(
            MarkdownLink::email("me@x.dev"),
            Some(MarkdownLink::Web(Url::parse("mailto:me@x.dev").unwrap()))
        );
    }

    #[test]
    fn images_load_only_web_and_local_sources() {
        let parse = |destination| MarkdownImageSource::parse(destination, "/docs/index.md");

        assert_eq!(
            parse("shot.png"),
            Some(MarkdownImageSource::File("/docs/shot.png".to_owned()))
        );
        assert_eq!(
            parse("https://x.dev/b.svg"),
            Some(MarkdownImageSource::Web(
                Url::parse("https://x.dev/b.svg").unwrap()
            ))
        );
        assert_eq!(parse("data:image/png;base64,AA=="), None);
        assert_eq!(parse("mailto:me@x.dev"), None);
    }

    #[test]
    fn headings_take_github_anchors_numbered_on_repeat() {
        let mut slugs = HeadingSlugs::default();

        assert_eq!(slugs.claim("Set up it!"), "set-up-it");
        assert_eq!(slugs.claim("Set up it"), "set-up-it-1");
        assert_eq!(slugs.claim("Set up it"), "set-up-it-2");
        assert_eq!(slugs.claim("Café_notes"), "café_notes");
    }
}
