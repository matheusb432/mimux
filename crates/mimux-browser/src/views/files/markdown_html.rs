//! Renders Markdown previews as HTML that is safe to insert into the app.
//!
//! Raw HTML is dropped. Local references resolve against the document path
//! and are handled by the file viewer, never by browser URL navigation.

use std::{collections::HashMap, mem, ops::Range};

use mimux_models::host_path;
use percent_encoding::percent_decode_str;
use pulldown_cmark::{CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd, html};
use url::Url;

use crate::views::files::syntax_tokens::SyntaxTokens;

/// Larger files preview only as source, because their rendered DOM would be
/// too heavy for a phone.
pub(crate) const MARKDOWN_RENDERED_BYTES_MAX: usize = 512 * 1024;

/// Names a heading or footnote that an in-document link can scroll to.
pub(crate) const MARKDOWN_ANCHOR_ATTRIBUTE: &str = "data-markdown-anchor";

/// Names the anchor an in-document link scrolls to, in place of navigating
/// the app to its `href` fragment.
pub(crate) const MARKDOWN_TARGET_ATTRIBUTE: &str = "data-markdown-target";

pub(super) const MARKDOWN_FILE_ATTRIBUTE: &str = "data-markdown-file";
pub(super) const MARKDOWN_IMAGE_ATTRIBUTE: &str = "data-markdown-image";
const MARKDOWN_IMAGES_MAX: usize = 16;

pub(super) struct RenderedMarkdown {
    html: String,
    images: Vec<String>,
}

impl RenderedMarkdown {
    pub(super) fn into_parts(self) -> (String, Vec<String>) {
        (self.html, self.images)
    }
}

/// Renders Markdown with the GitHub extensions. Code text that still
/// matches `source` takes its classes from `tokens`, which must have been
/// decoded against `source`.
pub(super) fn render_markdown_html(
    source: &str,
    tokens: &SyntaxTokens,
    document_path: &str,
) -> RenderedMarkdown {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS;
    let mut renderer = MarkdownRenderer::new(source, tokens, document_path);
    for (event, byte_range) in Parser::new_ext(source, options).into_offset_iter() {
        renderer.push(event, byte_range);
    }
    let mut html = String::with_capacity(source.len() * 2);
    html::push_html(&mut html, renderer.events.into_iter());
    RenderedMarkdown {
        html,
        images: renderer.images,
    }
}

struct MarkdownRenderer<'a> {
    source: &'a str,
    document_path: &'a str,
    images: Vec<String>,
    tokens: &'a SyntaxTokens,
    events: Vec<Event<'a>>,
    heading: Option<HeadingCapture<'a>>,
    image: Option<ImageCapture<'a>>,
    code_block_open: bool,
    inert_link_open: bool,
    heading_slugs: HeadingSlugs,
    footnote_numbers: HashMap<CowStr<'a>, usize>,
}

impl<'a> MarkdownRenderer<'a> {
    fn new(source: &'a str, tokens: &'a SyntaxTokens, document_path: &'a str) -> Self {
        Self {
            source,
            document_path,
            images: Vec::new(),
            tokens,
            events: Vec::new(),
            heading: None,
            image: None,
            code_block_open: false,
            inert_link_open: false,
            heading_slugs: HeadingSlugs::default(),
            footnote_numbers: HashMap::new(),
        }
    }

    fn push(&mut self, event: Event<'a>, byte_range: Range<usize>) {
        if let Some(image) = &mut self.image {
            if image.push(&event)
                && let Some(image) = self.image.take()
            {
                self.emit(image.into_event());
            }
            return;
        }
        match event {
            Event::Html(_)
            | Event::InlineHtml(_)
            | Event::Start(Tag::HtmlBlock)
            | Event::End(TagEnd::HtmlBlock) => {}
            Event::Start(Tag::Heading { level, .. }) => {
                self.heading = Some(HeadingCapture {
                    level,
                    events: Vec::new(),
                    text: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => self.close_heading(),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            }) => match LinkDestination::parse(link_type, &dest_url, self.document_path) {
                Some(destination) => self.emit(Event::Html(destination.open_tag(&title).into())),
                None => self.inert_link_open = true,
            },
            Event::End(TagEnd::Link) => {
                if !mem::take(&mut self.inert_link_open) {
                    self.emit(event);
                }
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                self.image = Some(ImageCapture {
                    source: self.image_source(&dest_url),
                    title,
                    alt: String::new(),
                    nested_images: 0,
                });
            }
            Event::Start(Tag::CodeBlock(_)) | Event::End(TagEnd::CodeBlock) => {
                self.code_block_open = matches!(event, Event::Start(_));
                self.emit(event);
            }
            Event::Start(Tag::MetadataBlock(_)) => {
                self.code_block_open = true;
                self.emit(Event::Html(
                    "<pre class=\"markdown-front-matter\"><code>".into(),
                ));
            }
            Event::End(TagEnd::MetadataBlock(_)) => {
                self.code_block_open = false;
                self.emit(Event::Html("</code></pre>\n".into()));
            }
            Event::Text(text) if self.code_block_open => {
                let html = code_html(self.source, self.tokens, &text, byte_range);
                self.emit(Event::Html(html.into()));
            }
            Event::Text(ref text) | Event::Code(ref text) => {
                if let Some(heading) = &mut self.heading {
                    heading.text.push_str(text);
                }
                self.emit(event);
            }
            Event::FootnoteReference(name) => {
                let number = self.footnote_number(name.clone());
                let link = LinkDestination::Anchor(footnote_anchor(&name)).open_tag("");
                self.emit(Event::Html(
                    format!("<sup class=\"markdown-footnote-reference\">{link}{number}</a></sup>")
                        .into(),
                ));
            }
            Event::Start(Tag::FootnoteDefinition(name)) => {
                let number = self.footnote_number(name.clone());
                let anchor = escaped(&footnote_anchor(&name));
                self.emit(Event::Html(
                    format!(
                        "<div class=\"markdown-footnote-definition\" \
                         {MARKDOWN_ANCHOR_ATTRIBUTE}=\"{anchor}\">\
                         <sup class=\"markdown-footnote-label\">{number}</sup>"
                    )
                    .into(),
                ));
            }
            event => self.emit(event),
        }
    }

    fn image_source(&mut self, destination: &str) -> Option<ImageSource> {
        if let Some(url) = absolute_url(destination, &IMAGE_SCHEMES) {
            return Some(ImageSource::Web(url));
        }
        let path = resolve_relative_file(self.document_path, destination)?;
        if let Some(index) = self.images.iter().position(|existing| existing == &path) {
            return Some(ImageSource::File(index));
        }
        if self.images.len() == MARKDOWN_IMAGES_MAX {
            return None;
        }
        let index = self.images.len();
        self.images.push(path);
        Some(ImageSource::File(index))
    }

    fn emit(&mut self, event: Event<'a>) {
        match &mut self.heading {
            Some(heading) => heading.events.push(event),
            None => self.events.push(event),
        }
    }

    fn close_heading(&mut self) {
        let Some(heading) = self.heading.take() else {
            return;
        };
        let anchor = escaped(&self.heading_slugs.claim(&heading.text));
        self.events.push(Event::Html(
            format!(
                "<{} {MARKDOWN_ANCHOR_ATTRIBUTE}=\"{anchor}\">",
                heading.level
            )
            .into(),
        ));
        self.events.extend(heading.events);
        self.events.push(Event::End(TagEnd::Heading(heading.level)));
    }

    /// Numbers footnotes in order of first reference or definition.
    fn footnote_number(&mut self, name: CowStr<'a>) -> usize {
        let next = self.footnote_numbers.len() + 1;
        *self.footnote_numbers.entry(name).or_insert(next)
    }
}

/// Buffers a heading until its text, and therefore its anchor, is known.
struct HeadingCapture<'a> {
    level: HeadingLevel,
    events: Vec<Event<'a>>,
    text: String,
}

enum ImageSource {
    Web(Url),
    File(usize),
}

/// Collects an image's description, which becomes its `alt` text.
struct ImageCapture<'a> {
    source: Option<ImageSource>,
    title: CowStr<'a>,
    alt: String,
    nested_images: usize,
}

impl<'a> ImageCapture<'a> {
    /// Returns `true` once the image's own end tag arrives.
    fn push(&mut self, event: &Event<'a>) -> bool {
        match event {
            Event::Start(Tag::Image { .. }) => self.nested_images += 1,
            Event::End(TagEnd::Image) if self.nested_images == 0 => return true,
            Event::End(TagEnd::Image) => self.nested_images -= 1,
            Event::Text(text) | Event::Code(text) => self.alt.push_str(text),
            Event::SoftBreak | Event::HardBreak => self.alt.push(' '),
            _ => {}
        }
        false
    }

    /// Renders a loadable image, or only its description otherwise.
    fn into_event(self) -> Event<'a> {
        let Some(source) = self.source else {
            return Event::Text(self.alt.into());
        };
        let title = optional_title_attribute(&self.title);
        let source = match source {
            ImageSource::Web(url) => format!("src=\"{}\"", escaped(url.as_str())),
            ImageSource::File(index) => format!("{MARKDOWN_IMAGE_ATTRIBUTE}=\"{index}\""),
        };
        Event::Html(
            format!(
                "<img {source} alt=\"{}\"{title} loading=\"lazy\" referrerpolicy=\"no-referrer\">",
                escaped(&self.alt),
            )
            .into(),
        )
    }
}

/// A link destination the preview can follow.
#[derive(Debug, PartialEq, Eq)]
enum LinkDestination {
    /// Opens in a new browser tab.
    Web(Url),
    /// Scrolls to a heading or footnote in the same document.
    Anchor(String),
    File(String),
}

impl LinkDestination {
    /// Returns `None` for destinations the preview cannot follow, such as
    /// script URLs and root-relative browser URLs.
    fn parse(link_type: LinkType, destination: &str, document_path: &str) -> Option<Self> {
        if link_type == LinkType::Email {
            return Url::parse(&format!("mailto:{destination}"))
                .ok()
                .map(Self::Web);
        }
        match destination.strip_prefix('#') {
            Some("") => None,
            Some(fragment) => Some(Self::Anchor(fragment.to_owned())),
            None => absolute_url(destination, &LINK_SCHEMES)
                .map(Self::Web)
                .or_else(|| resolve_relative_file(document_path, destination).map(Self::File)),
        }
    }

    fn open_tag(&self, title: &str) -> String {
        let title = optional_title_attribute(title);
        match self {
            Self::Web(url) => format!(
                "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\"{title}>",
                escaped(url.as_str())
            ),
            Self::File(path) => format!(
                "<a href=\"#\" {MARKDOWN_FILE_ATTRIBUTE}=\"{}\"{title}>",
                escaped(path)
            ),
            Self::Anchor(anchor) => {
                let anchor = escaped(anchor);
                format!("<a href=\"#{anchor}\" {MARKDOWN_TARGET_ATTRIBUTE}=\"{anchor}\"{title}>")
            }
        }
    }
}

/// URL queries and fragments are not part of a filesystem name. Decode only
/// the reference: the document path is already a literal filesystem path.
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

fn optional_title_attribute(title: &str) -> String {
    if title.is_empty() {
        String::new()
    } else {
        format!(" title=\"{}\"", escaped(title))
    }
}

fn footnote_anchor(name: &str) -> String {
    format!("footnote-{name}")
}

const LINK_SCHEMES: [&str; 3] = ["http", "https", "mailto"];
const IMAGE_SCHEMES: [&str; 2] = ["http", "https"];

/// Accepts only absolute URLs, since relative ones would resolve against the
/// app rather than the file.
fn absolute_url(destination: &str, schemes: &[&str]) -> Option<Url> {
    Url::parse(destination)
        .ok()
        .filter(|url| schemes.contains(&url.scheme()))
}

/// Highlights code text when it is the exact source slice the tokens
/// describe. Tab expansion inside containers adds padding with no source
/// bytes, so that text stays plain.
fn code_html(source: &str, tokens: &SyntaxTokens, text: &str, byte_range: Range<usize>) -> String {
    let mut html = String::with_capacity(text.len() * 2);
    if source.get(byte_range.clone()) != Some(text) {
        push_escaped(&mut html, text);
        return html;
    }
    for (segment, class) in tokens.segments(byte_range) {
        match class {
            Some(class) => {
                html.push_str("<span class=\"");
                html.push_str(class.css_class());
                html.push_str("\">");
                push_escaped(&mut html, &source[segment]);
                html.push_str("</span>");
            }
            None => push_escaped(&mut html, &source[segment]),
        }
    }
    html
}

fn escaped(text: &str) -> String {
    let mut html = String::with_capacity(text.len());
    push_escaped(&mut html, text);
    html
}

/// Escapes text for element content and double-quoted attribute values.
fn push_escaped(html: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            _ => html.push(character),
        }
    }
}

/// Assigns GitHub-compatible heading anchors, numbering repeats.
#[derive(Default)]
struct HeadingSlugs {
    occurrences: HashMap<String, usize>,
}

impl HeadingSlugs {
    fn claim(&mut self, heading_text: &str) -> String {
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

#[cfg(test)]
mod tests {
    use mimux_wire::pb;

    use super::*;

    fn render(source: &str) -> String {
        render_markdown_html(source, &SyntaxTokens::default(), "/docs/index.md").html
    }

    /// Renders with tokens given as (gap, length, class) triples.
    fn render_highlighted(source: &str, tokens: &[(u32, u32, pb::SyntaxTokenClass)]) -> String {
        let highlight = pb::SyntaxHighlight {
            token_byte_gaps: tokens.iter().map(|token| token.0).collect(),
            token_byte_lengths: tokens.iter().map(|token| token.1).collect(),
            token_classes: tokens.iter().map(|token| i32::from(token.2)).collect(),
        };
        let tokens = SyntaxTokens::decode(&highlight, source.as_bytes()).unwrap();
        render_markdown_html(source, &tokens, "/docs/index.md").html
    }

    #[test]
    fn raw_html_is_dropped_but_text_between_inline_tags_remains() {
        let html = render(
            "<p align=\"center\"><img src=\"x\" onerror=\"alert(1)\"></p>\n\n\
             Press <kbd>Ctrl</kbd>\n",
        );

        assert_eq!(html, "<p>Press Ctrl</p>\n");
    }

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
    fn local_images_are_bounded_and_repeated_paths_share_the_same_slot() {
        use std::fmt::Write as _;

        let mut source = String::new();
        for index in 0..=MARKDOWN_IMAGES_MAX {
            write!(source, "![image {index}](images/{index}.png) ").unwrap();
        }
        source.push_str("![repeat](./images/0.png) ![unsafe](javascript:alert(1))");
        let rendered = render_markdown_html(&source, &SyntaxTokens::default(), "/docs/index.md");
        assert_eq!(rendered.images.len(), MARKDOWN_IMAGES_MAX);
        assert_eq!(rendered.images[0], "/docs/images/0.png");
        assert_eq!(
            rendered.html.matches("data-markdown-image=\"0\"").count(),
            2
        );
        assert!(rendered.html.contains("image 16 <img"));
        assert!(rendered.html.ends_with("unsafe</p>\n"));
    }

    #[test]
    fn local_file_attributes_escape_decoded_filenames() {
        let html = render("[file](a%22%3E%3Cscript%3E.md)");
        assert_eq!(
            html,
            "<p><a href=\"#\" data-markdown-file=\"/docs/a&quot;&gt;&lt;script&gt;.md\">file</a></p>\n"
        );
    }

    #[test]
    fn links_follow_web_local_files_and_in_document_destinations() {
        let html = render(
            "[script](JaVaScRiPt:alert(1)) [relative](docs/setup.md) \
             [web](https://x.dev/?a=1&b=\"2\" \"a \\\"title\\\"\") <me@x.dev> [section](#setup)\n",
        );

        assert_eq!(
            html,
            "<p>script <a href=\"#\" data-markdown-file=\"/docs/docs/setup.md\">relative</a> \
             <a href=\"https://x.dev/?a=1&amp;b=%222%22\" target=\"_blank\" \
             rel=\"noopener noreferrer\" title=\"a &quot;title&quot;\">web</a> \
             <a href=\"mailto:me@x.dev\" target=\"_blank\" rel=\"noopener noreferrer\">me@x.dev</a> \
             <a href=\"#setup\" data-markdown-target=\"setup\">section</a></p>\n"
        );
    }

    #[test]
    fn images_load_web_sources_and_mark_local_files_for_query_loading() {
        let html = render(
            "![relative](shot.png) ![inline](data:image/png;base64,AA==) \
             [![badge](https://x.dev/b.svg)](https://x.dev)\n",
        );

        assert_eq!(
            html,
            "<p><img data-markdown-image=\"0\" alt=\"relative\" loading=\"lazy\" referrerpolicy=\"no-referrer\"> inline <a href=\"https://x.dev/\" target=\"_blank\" \
             rel=\"noopener noreferrer\"><img src=\"https://x.dev/b.svg\" alt=\"badge\" \
             loading=\"lazy\" referrerpolicy=\"no-referrer\"></a></p>\n"
        );
    }

    #[test]
    fn headings_take_github_anchors_numbered_on_repeat() {
        let html = render("# Set `up` it!\n## Set up it\n## Set up it\n### Café_notes\n");

        assert_eq!(
            html,
            "<h1 data-markdown-anchor=\"set-up-it\">Set <code>up</code> it!</h1>\n\
             <h2 data-markdown-anchor=\"set-up-it-1\">Set up it</h2>\n\
             <h2 data-markdown-anchor=\"set-up-it-2\">Set up it</h2>\n\
             <h3 data-markdown-anchor=\"café_notes\">Café_notes</h3>\n"
        );
    }

    #[test]
    fn footnotes_number_by_first_use_and_target_their_definitions() {
        let html = render("A[^z] B[^a] C[^z]\n\n[^a]: first\n[^z]: second\n");

        assert!(html.contains(
            "A<sup class=\"markdown-footnote-reference\"><a href=\"#footnote-z\" \
             data-markdown-target=\"footnote-z\">1</a></sup>"
        ));
        assert!(html.contains("data-markdown-target=\"footnote-a\">2</a>"));
        assert!(html.contains(
            "<div class=\"markdown-footnote-definition\" data-markdown-anchor=\"footnote-a\">\
             <sup class=\"markdown-footnote-label\">2</sup>"
        ));
    }

    #[test]
    fn code_takes_source_tokens_except_for_synthetic_indentation() {
        let fenced = render_highlighted(
            "```rust\r\nfn main() {}\r\n```\r\n",
            &[(9, 2, pb::SyntaxTokenClass::Keyword)],
        );
        let tabbed = render_highlighted(">\t\tfn <b>\n", &[(3, 2, pb::SyntaxTokenClass::Keyword)]);

        assert_eq!(
            fenced,
            "<pre><code class=\"language-rust\">\
             <span class=\"syntax-keyword\">fn</span> main() {}\n</code></pre>\n"
        );
        assert_eq!(
            tabbed,
            "<blockquote>\n<pre><code>  <span class=\"syntax-keyword\">fn</span> \
             &lt;b&gt;\n</code></pre>\n</blockquote>\n"
        );
    }

    #[test]
    fn front_matter_renders_as_code() {
        let html = render_highlighted(
            "---\nid: 1\n---\n# Title\n",
            &[(4, 2, pb::SyntaxTokenClass::Variable)],
        );

        assert_eq!(
            html,
            "<pre class=\"markdown-front-matter\"><code>\
             <span class=\"syntax-variable\">id</span>: 1\n</code></pre>\n\
             <h1 data-markdown-anchor=\"title\">Title</h1>\n"
        );
    }
}
