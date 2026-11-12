//! Converts Markdown into styled runs for a text view, under the browser preview's rules: raw HTML
//! is dropped, links and images resolve through the shared link rules, headings and footnotes
//! provide anchors, and code takes the file's syntax tokens.

use std::{borrow::Cow, collections::HashMap, mem, ops::Range};

use bitflags::bitflags;
use mimux_models::file_preview::{
    markdown::{HeadingSlugs, MarkdownImageSource, MarkdownLink, footnote_anchor},
    syntax_tokens::{SyntaxTokenClass, SyntaxTokens},
};
use pulldown_cmark::{BlockQuoteKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};

const BULLET: &str = "• ";
const TABLE_CELL_SEPARATOR: &str = " │ ";
/// Shown for an image without a description, so its link stays visible.
const IMAGE_DESCRIPTION_FALLBACK: &str = "Image";

/// A Markdown document as styled runs, with where its links lead and where its anchors start.
///
/// Offsets count characters across the concatenated runs, as a text view's buffer does.
#[derive(Debug, Default)]
pub struct MarkdownDocument {
    runs: Vec<MarkdownRun>,
    links: Vec<MarkdownLinkSpan>,
    anchors: HashMap<String, usize>,
}

/// Consecutive text in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownRun {
    pub text: String,
    pub style: MarkdownStyle,
}

#[derive(Debug)]
struct MarkdownLinkSpan {
    chars: Range<usize>,
    link: MarkdownLink,
}

/// How a run looks: its block, its containers' nesting, and its inline emphasis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownStyle {
    pub block: MarkdownBlock,
    pub quote_depth: u8,
    pub list_depth: u8,
    pub inline: MarkdownInline,
    /// The class code text takes from the file's syntax tokens.
    pub syntax: Option<SyntaxTokenClass>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownBlock {
    #[default]
    Paragraph,
    Heading(MarkdownHeadingLevel),
    /// Fenced, indented, and front-matter code.
    Code,
    /// A thematic break, drawn across its line; the line holds one space, since text views draw
    /// no paragraph background for an empty line.
    Rule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownHeadingLevel {
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct MarkdownInline: u8 {
        const EMPHASIS = 1;
        const STRONG = 1 << 1;
        const STRIKETHROUGH = 1 << 2;
        const CODE = 1 << 3;
        /// Text that follows a link when activated.
        const LINK = 1 << 4;
        /// An image's description, shown in place of the image.
        const IMAGE = 1 << 5;
        const SUPERSCRIPT = 1 << 6;
        /// List bullets and numbers, task boxes, table cell separators, and footnote labels.
        const MARKER = 1 << 7;
    }
}

impl MarkdownDocument {
    /// Renders `source` with the GitHub extensions the browser preview enables. Code text that
    /// still matches `source` takes its classes from `tokens`, which must have been validated
    /// against `source`; local links and images resolve against `document_path`.
    #[must_use]
    pub fn render(source: &str, tokens: &SyntaxTokens, document_path: &str) -> Self {
        let mut renderer = Renderer::new(source, tokens, document_path);
        for (event, byte_range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
            renderer.push_event(event, byte_range);
        }
        renderer.document
    }

    #[must_use]
    pub fn runs(&self) -> &[MarkdownRun] {
        &self.runs
    }

    /// The innermost link covering the character at `offset_chars`.
    #[must_use]
    pub fn link_at(&self, offset_chars: usize) -> Option<&MarkdownLink> {
        self.links
            .iter()
            .filter(|span| span.chars.contains(&offset_chars))
            .min_by_key(|span| span.chars.len())
            .map(|span| &span.link)
    }

    /// Where the heading or footnote definition an in-document link names starts.
    #[must_use]
    pub fn anchor_offset(&self, anchor: &str) -> Option<usize> {
        self.anchors.get(anchor).copied()
    }
}

fn parser_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
}

struct Renderer<'a> {
    source: &'a str,
    tokens: &'a SyntaxTokens,
    document_path: &'a str,
    document: MarkdownDocument,
    length_chars: usize,
    at_line_start: bool,
    /// A blank line separates the next block from the previous one.
    gap_pending: bool,
    /// A list item's or footnote's marker, written before its first text so its first block
    /// continues the marker's line.
    pending_marker: Option<String>,
    block: MarkdownBlock,
    quote_depth: u8,
    /// The next number of each open list, outermost first; `None` for bulleted lists.
    lists: Vec<Option<u64>>,
    inline: MarkdownInline,
    inline_stack: Vec<MarkdownInline>,
    link: Option<OpenLink>,
    heading: Option<OpenHeading>,
    image: Option<ImageCapture>,
    table_cells: usize,
    heading_slugs: HeadingSlugs,
    footnote_numbers: HashMap<String, usize>,
}

struct OpenLink {
    start_chars: usize,
    link: MarkdownLink,
}

/// A heading's start and text, whose anchor is known once the heading ends.
struct OpenHeading {
    start_chars: usize,
    text: String,
}

impl<'a> Renderer<'a> {
    fn new(source: &'a str, tokens: &'a SyntaxTokens, document_path: &'a str) -> Self {
        Self {
            source,
            tokens,
            document_path,
            document: MarkdownDocument::default(),
            length_chars: 0,
            at_line_start: true,
            gap_pending: false,
            pending_marker: None,
            block: MarkdownBlock::Paragraph,
            quote_depth: 0,
            lists: Vec::new(),
            inline: MarkdownInline::empty(),
            inline_stack: Vec::new(),
            link: None,
            heading: None,
            image: None,
            table_cells: 0,
            heading_slugs: HeadingSlugs::default(),
            footnote_numbers: HashMap::new(),
        }
    }

    fn push_event(&mut self, event: Event<'a>, byte_range: Range<usize>) {
        if let Some(image) = &mut self.image {
            if image.push(&event)
                && let Some(image) = self.image.take()
            {
                self.close_image(image);
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) if self.block == MarkdownBlock::Code => {
                self.code_text(&text, byte_range);
            }
            Event::Text(text) => {
                self.heading_text(&text);
                self.push(&text, self.style());
            }
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.heading_text(&text);
                self.push(&text, self.style_with(MarkdownInline::CODE));
            }
            Event::Html(_) | Event::InlineHtml(_) => {}
            Event::FootnoteReference(name) => self.footnote_reference(&name),
            Event::SoftBreak => self.push(" ", self.style()),
            Event::HardBreak => self.push("\n", self.style()),
            Event::Rule => {
                self.start_block();
                let style = MarkdownStyle {
                    block: MarkdownBlock::Rule,
                    ..self.container_style()
                };
                self.push(" \n", style);
                self.gap_pending = true;
            }
            Event::TaskListMarker(checked) => {
                let checkbox = if checked { "☑ " } else { "☐ " };
                self.pending_marker = Some(match self.pending_marker.take() {
                    Some(marker) if marker != BULLET => marker + checkbox,
                    _ => checkbox.to_owned(),
                });
            }
        }
    }

    fn start(&mut self, tag: Tag<'a>) {
        match tag {
            Tag::Paragraph | Tag::Table(_) | Tag::DefinitionListDefinition => self.start_block(),
            Tag::Heading { level, .. } => {
                self.start_block();
                self.block = MarkdownBlock::Heading(heading_level(level));
                self.heading = Some(OpenHeading {
                    start_chars: self.length_chars,
                    text: String::new(),
                });
            }
            Tag::BlockQuote(kind) => {
                self.start_block();
                self.quote_depth = self.quote_depth.saturating_add(1);
                if let Some(kind) = kind {
                    self.push(
                        block_quote_label(kind),
                        self.style_with(MarkdownInline::STRONG),
                    );
                    self.end_line(self.container_style());
                }
            }
            Tag::CodeBlock(_) | Tag::MetadataBlock(_) => {
                self.start_block();
                self.block = MarkdownBlock::Code;
            }
            Tag::List(first_number) => {
                self.start_block();
                self.lists.push(first_number);
            }
            Tag::Item => self.start_item(),
            Tag::FootnoteDefinition(name) => {
                self.start_block();
                let number = self.footnote_number(&name);
                self.document
                    .anchors
                    .entry(footnote_anchor(&name))
                    .or_insert(self.length_chars);
                self.pending_marker = Some(format!("[{number}] "));
            }
            Tag::DefinitionListTitle => {
                self.start_block();
                self.open_inline(MarkdownInline::STRONG);
            }
            Tag::TableHead => {
                self.table_cells = 0;
                self.open_inline(MarkdownInline::STRONG);
            }
            Tag::TableRow => self.table_cells = 0,
            Tag::TableCell => {
                if self.table_cells > 0 {
                    self.push(TABLE_CELL_SEPARATOR, self.marker_style());
                }
                self.table_cells += 1;
            }
            Tag::Emphasis => self.open_inline(MarkdownInline::EMPHASIS),
            Tag::Strong => self.open_inline(MarkdownInline::STRONG),
            Tag::Strikethrough => self.open_inline(MarkdownInline::STRIKETHROUGH),
            Tag::Superscript => self.open_inline(MarkdownInline::SUPERSCRIPT),
            Tag::Subscript => self.open_inline(MarkdownInline::empty()),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => self.start_link(link_type, &dest_url),
            Tag::Image { dest_url, .. } => {
                // An image inside a link follows that link.
                let link = if self.link.is_some() {
                    None
                } else {
                    MarkdownImageSource::parse(&dest_url, self.document_path)
                        .map(MarkdownLink::from)
                };
                self.image = Some(ImageCapture {
                    link,
                    description: String::new(),
                    nested_images: 0,
                });
            }
            Tag::HtmlBlock | Tag::DefinitionList => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::DefinitionListDefinition | TagEnd::Table => {
                self.end_block();
            }
            TagEnd::FootnoteDefinition => {
                self.flush_marker();
                self.end_block();
            }
            TagEnd::Heading(_) => {
                if let Some(heading) = self.heading.take() {
                    let anchor = self.heading_slugs.claim(&heading.text);
                    self.document
                        .anchors
                        .entry(anchor)
                        .or_insert(heading.start_chars);
                }
                self.end_block();
                self.block = MarkdownBlock::Paragraph;
            }
            TagEnd::BlockQuote(_) => {
                self.end_line(self.container_style());
                self.quote_depth = self.quote_depth.saturating_sub(1);
                self.gap_pending = true;
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => {
                self.end_block();
                self.block = MarkdownBlock::Paragraph;
            }
            TagEnd::List(_) => {
                self.lists.pop();
                if self.lists.is_empty() {
                    self.end_line(self.container_style());
                    self.gap_pending = true;
                }
            }
            TagEnd::Item => {
                self.flush_marker();
                self.end_line(self.container_style());
            }
            TagEnd::DefinitionListTitle | TagEnd::TableHead => {
                self.close_inline();
                self.end_line(self.container_style());
            }
            TagEnd::TableRow => self.end_line(self.container_style()),
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript => self.close_inline(),
            TagEnd::Link => {
                self.close_inline();
                if let Some(open) = self.link.take() {
                    self.document.links.push(MarkdownLinkSpan {
                        chars: open.start_chars..self.length_chars,
                        link: open.link,
                    });
                }
            }
            TagEnd::HtmlBlock | TagEnd::DefinitionList | TagEnd::TableCell | TagEnd::Image => {}
        }
    }

    fn start_item(&mut self) {
        self.flush_marker();
        self.end_line(self.container_style());
        if mem::take(&mut self.gap_pending) {
            self.push("\n", self.container_style());
        }
        self.pending_marker = Some(match self.lists.last_mut() {
            Some(Some(number)) => {
                let marker = format!("{number}. ");
                *number = number.saturating_add(1);
                marker
            }
            _ => BULLET.to_owned(),
        });
    }

    fn start_link(&mut self, link_type: LinkType, destination: &str) {
        let link = if link_type == LinkType::Email {
            MarkdownLink::email(destination)
        } else {
            MarkdownLink::parse(destination, self.document_path)
        };
        let Some(link) = link else {
            self.open_inline(MarkdownInline::empty());
            return;
        };
        self.open_inline(MarkdownInline::LINK);
        self.link = Some(OpenLink {
            start_chars: self.length_chars,
            link,
        });
    }

    /// Highlights code text when it is the exact source slice the tokens describe; tab expansion
    /// inside containers adds padding with no source bytes, so that text stays plain.
    fn code_text(&mut self, text: &str, byte_range: Range<usize>) {
        let (source, tokens, style) = (self.source, self.tokens, self.style());
        if source.get(byte_range.clone()) != Some(text) {
            self.push(text, style);
            return;
        }
        for (segment, class) in tokens.segments(byte_range) {
            self.push(
                &source[segment],
                MarkdownStyle {
                    syntax: class,
                    ..style
                },
            );
        }
    }

    fn heading_text(&mut self, text: &str) {
        if let Some(heading) = &mut self.heading {
            heading.text.push_str(text);
        }
    }

    fn footnote_reference(&mut self, name: &str) {
        let number = self.footnote_number(name);
        let start_chars = self.length_chars;
        self.push(
            &format!("[{number}]"),
            self.style_with(MarkdownInline::SUPERSCRIPT | MarkdownInline::LINK),
        );
        self.document.links.push(MarkdownLinkSpan {
            chars: start_chars..self.length_chars,
            link: MarkdownLink::Anchor(footnote_anchor(name)),
        });
    }

    /// Numbers footnotes in order of first reference or definition.
    fn footnote_number(&mut self, name: &str) -> usize {
        let next = self.footnote_numbers.len() + 1;
        *self.footnote_numbers.entry(name.to_owned()).or_insert(next)
    }

    fn close_image(&mut self, image: ImageCapture) {
        let description = if image.description.trim().is_empty() {
            IMAGE_DESCRIPTION_FALLBACK
        } else {
            &image.description
        };
        let Some(link) = image.link else {
            self.push(description, self.style_with(MarkdownInline::IMAGE));
            return;
        };
        let start_chars = self.length_chars;
        self.push(
            description,
            self.style_with(MarkdownInline::IMAGE | MarkdownInline::LINK),
        );
        self.document.links.push(MarkdownLinkSpan {
            chars: start_chars..self.length_chars,
            link,
        });
    }

    fn open_inline(&mut self, inline: MarkdownInline) {
        self.inline_stack.push(self.inline);
        self.inline |= inline;
    }

    fn close_inline(&mut self) {
        if let Some(inline) = self.inline_stack.pop() {
            self.inline = inline;
        }
    }

    /// Ends the current line and separates the new block from a finished one, unless the block
    /// continues a marker's line.
    fn start_block(&mut self) {
        if self.pending_marker.is_some() {
            return;
        }
        let style = self.container_style();
        self.end_line(style);
        if mem::take(&mut self.gap_pending) && self.length_chars > 0 {
            self.push("\n", style);
        }
    }

    fn end_block(&mut self) {
        let style = MarkdownStyle {
            inline: MarkdownInline::empty(),
            syntax: None,
            ..self.style()
        };
        self.end_line(style);
        self.gap_pending = true;
    }

    fn end_line(&mut self, style: MarkdownStyle) {
        if !self.at_line_start {
            self.push("\n", style);
        }
    }

    fn flush_marker(&mut self) {
        if let Some(marker) = self.pending_marker.take() {
            self.append(&marker, self.marker_style());
        }
    }

    fn push(&mut self, text: &str, style: MarkdownStyle) {
        if text.is_empty() {
            return;
        }
        self.flush_marker();
        self.append(text, style);
    }

    fn append(&mut self, text: &str, style: MarkdownStyle) {
        // CommonMark replaces U+0000, which a text view refuses, with one replacement character,
        // so character offsets stay put.
        let text = if text.contains('\0') {
            Cow::Owned(text.replace('\0', "\u{fffd}"))
        } else {
            Cow::Borrowed(text)
        };
        self.length_chars += text.chars().count();
        self.at_line_start = text.ends_with('\n');
        match self.document.runs.last_mut() {
            Some(run) if run.style == style => run.text.push_str(&text),
            _ => self.document.runs.push(MarkdownRun {
                text: text.into_owned(),
                style,
            }),
        }
    }

    fn style(&self) -> MarkdownStyle {
        MarkdownStyle {
            block: self.block,
            quote_depth: self.quote_depth,
            list_depth: u8::try_from(self.lists.len()).unwrap_or(u8::MAX),
            inline: self.inline,
            syntax: None,
        }
    }

    fn style_with(&self, inline: MarkdownInline) -> MarkdownStyle {
        let mut style = self.style();
        style.inline |= inline;
        style
    }

    /// The style of text between blocks: their containers' nesting without block or emphasis.
    fn container_style(&self) -> MarkdownStyle {
        MarkdownStyle {
            block: MarkdownBlock::Paragraph,
            inline: MarkdownInline::empty(),
            ..self.style()
        }
    }

    fn marker_style(&self) -> MarkdownStyle {
        MarkdownStyle {
            inline: MarkdownInline::MARKER,
            ..self.container_style()
        }
    }
}

/// Collects an image's description, which takes its place.
struct ImageCapture {
    link: Option<MarkdownLink>,
    description: String,
    nested_images: usize,
}

impl ImageCapture {
    /// Returns `true` once the image's own end tag arrives.
    fn push(&mut self, event: &Event<'_>) -> bool {
        match event {
            Event::Start(Tag::Image { .. }) => self.nested_images += 1,
            Event::End(TagEnd::Image) if self.nested_images == 0 => return true,
            Event::End(TagEnd::Image) => self.nested_images -= 1,
            Event::Text(text) | Event::Code(text) => self.description.push_str(text),
            Event::SoftBreak | Event::HardBreak => self.description.push(' '),
            _ => {}
        }
        false
    }
}

const fn heading_level(level: HeadingLevel) -> MarkdownHeadingLevel {
    match level {
        HeadingLevel::H1 => MarkdownHeadingLevel::H1,
        HeadingLevel::H2 => MarkdownHeadingLevel::H2,
        HeadingLevel::H3 => MarkdownHeadingLevel::H3,
        HeadingLevel::H4 => MarkdownHeadingLevel::H4,
        HeadingLevel::H5 => MarkdownHeadingLevel::H5,
        HeadingLevel::H6 => MarkdownHeadingLevel::H6,
    }
}

const fn block_quote_label(kind: BlockQuoteKind) -> &'static str {
    match kind {
        BlockQuoteKind::Note => "Note",
        BlockQuoteKind::Tip => "Tip",
        BlockQuoteKind::Important => "Important",
        BlockQuoteKind::Warning => "Warning",
        BlockQuoteKind::Caution => "Caution",
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::file_preview::syntax_tokens::SyntaxToken;

    use super::*;

    const DOCUMENT_PATH: &str = "/docs/notes/index.md";

    fn render(source: &str) -> MarkdownDocument {
        MarkdownDocument::render(source, &SyntaxTokens::default(), DOCUMENT_PATH)
    }

    fn text(document: &MarkdownDocument) -> String {
        document
            .runs()
            .iter()
            .map(|run| run.text.as_str())
            .collect()
    }

    /// The style of the first run containing `needle`.
    fn style_of(document: &MarkdownDocument, needle: &str) -> MarkdownStyle {
        document
            .runs()
            .iter()
            .find(|run| run.text.contains(needle))
            .map(|run| run.style)
            .unwrap()
    }

    fn web(url: &str) -> MarkdownLink {
        let link = MarkdownLink::parse(url, DOCUMENT_PATH).unwrap();
        assert!(matches!(link, MarkdownLink::Web(_)), "{url}");
        link
    }

    fn offset_of(document: &MarkdownDocument, needle: &str) -> usize {
        let text = text(document);
        text[..text.find(needle).unwrap()].chars().count()
    }

    #[test]
    fn blocks_end_their_lines_and_blank_lines_separate_them() {
        let document = render("# Title\n\nSome *em*, **strong**, ~~gone~~, and `code`.\n");

        assert_eq!(
            text(&document),
            "Title\n\nSome em, strong, gone, and code.\n"
        );
        assert_eq!(
            style_of(&document, "Title").block,
            MarkdownBlock::Heading(MarkdownHeadingLevel::H1)
        );
        for (needle, inline) in [
            ("em", MarkdownInline::EMPHASIS),
            ("strong", MarkdownInline::STRONG),
            ("gone", MarkdownInline::STRIKETHROUGH),
            ("code", MarkdownInline::CODE),
            ("Some", MarkdownInline::empty()),
        ] {
            assert_eq!(style_of(&document, needle).inline, inline, "{needle}");
        }
    }

    #[test]
    fn nested_emphasis_restores_the_outer_style() {
        let document = render("*a **b** c*\n");

        assert_eq!(text(&document), "a b c\n");
        assert_eq!(
            style_of(&document, "b").inline,
            MarkdownInline::EMPHASIS | MarkdownInline::STRONG
        );
        assert_eq!(style_of(&document, " c").inline, MarkdownInline::EMPHASIS);
    }

    #[test]
    fn lists_mark_items_and_nest_without_blank_lines() {
        let document = render("- one\n- two\n  1. nested\n  2. again\n- [x] done\n\nAfter\n");

        assert_eq!(
            text(&document),
            "• one\n• two\n1. nested\n2. again\n☑ done\n\nAfter\n"
        );
        assert_eq!(style_of(&document, "one").list_depth, 1);
        assert_eq!(style_of(&document, "nested").list_depth, 2);
        assert_eq!(style_of(&document, "1. ").inline, MarkdownInline::MARKER);
        assert_eq!(style_of(&document, "After").list_depth, 0);
    }

    #[test]
    fn loose_list_items_are_separated_by_blank_lines() {
        let document = render("3. first\n\n4. second\n");

        assert_eq!(text(&document), "3. first\n\n4. second\n");
    }

    #[test]
    fn quotes_nest_and_rules_take_their_own_line() {
        let document = render("> quoted\n>\n> > deeper\n\n---\n\nend\n");

        assert_eq!(text(&document), "quoted\n\ndeeper\n\n \n\nend\n");
        assert_eq!(style_of(&document, "quoted").quote_depth, 1);
        assert_eq!(style_of(&document, "deeper").quote_depth, 2);
        assert_eq!(
            document
                .runs()
                .iter()
                .filter(|run| run.style.block == MarkdownBlock::Rule)
                .map(|run| run.text.as_str())
                .collect::<Vec<_>>(),
            [" \n"]
        );
        assert_eq!(style_of(&document, "end").quote_depth, 0);
    }

    #[test]
    fn alerts_name_their_kind() {
        let document = render("> [!WARNING]\n> Careful\n");

        assert_eq!(text(&document), "Warning\nCareful\n");
        assert_eq!(
            style_of(&document, "Warning").inline,
            MarkdownInline::STRONG
        );
    }

    #[test]
    fn code_takes_source_tokens_except_for_synthetic_indentation() {
        let source = "```rust\nfn main() {}\n```\n\n>\t\tfn x\n";
        let tokens = SyntaxTokens::try_new(
            source,
            vec![
                SyntaxToken::new(8..10, SyntaxTokenClass::Keyword),
                SyntaxToken::new(29..31, SyntaxTokenClass::Keyword),
            ],
        )
        .unwrap();
        let document = MarkdownDocument::render(source, &tokens, DOCUMENT_PATH);
        let code = MarkdownStyle {
            block: MarkdownBlock::Code,
            ..MarkdownStyle::default()
        };

        assert_eq!(
            document.runs()[..2],
            [
                MarkdownRun {
                    text: "fn".to_owned(),
                    style: MarkdownStyle {
                        syntax: Some(SyntaxTokenClass::Keyword),
                        ..code
                    },
                },
                MarkdownRun {
                    text: " main() {}\n".to_owned(),
                    style: code,
                },
            ]
        );
        assert_eq!(
            document.runs()[3..]
                .iter()
                .map(|run| (run.text.as_str(), run.style.quote_depth, run.style.syntax))
                .collect::<Vec<_>>(),
            [
                ("  ", 1, None),
                ("fn", 1, Some(SyntaxTokenClass::Keyword)),
                (" x\n", 1, None),
            ]
        );
    }

    #[test]
    fn front_matter_renders_as_code() {
        let document = render("---\nid: 1\n---\n# Title\n");

        assert_eq!(text(&document), "id: 1\n\nTitle\n");
        assert_eq!(style_of(&document, "id: 1").block, MarkdownBlock::Code);
    }

    #[test]
    fn raw_html_is_dropped_but_text_between_inline_tags_remains() {
        let document = render(
            "<p align=\"center\"><img src=\"x\" onerror=\"alert(1)\"></p>\n\n\
             Press <kbd>Ctrl</kbd>\n",
        );

        assert_eq!(text(&document), "Press Ctrl\n");
    }

    #[test]
    fn links_report_web_file_and_anchor_targets_and_unsafe_ones_stay_inert() {
        let document = render(
            "[guide](../guide.md) [web](https://x.dev/a) [script](javascript:alert(1)) \
             [top](#title) <me@x.dev>\n",
        );
        let link_at = |needle| document.link_at(offset_of(&document, needle));

        assert_eq!(
            link_at("guide"),
            Some(&MarkdownLink::File("/docs/guide.md".to_owned()))
        );
        assert_eq!(link_at("web"), Some(&web("https://x.dev/a")));
        assert_eq!(link_at("script"), None);
        assert_eq!(
            style_of(&document, "script").inline,
            MarkdownInline::empty()
        );
        assert_eq!(
            link_at("top"),
            Some(&MarkdownLink::Anchor("title".to_owned()))
        );
        assert_eq!(
            link_at("me@x.dev"),
            Some(&MarkdownLink::email("me@x.dev").unwrap())
        );
        assert_eq!(style_of(&document, "guide").inline, MarkdownInline::LINK);
        assert_eq!(link_at(" "), None);
    }

    #[test]
    fn headings_and_footnotes_provide_anchors_their_links_scroll_to() {
        let document = render("# Set `up`\n\nText[^n] and more.\n\n## Set up\n\n[^n]: The note.\n");

        assert_eq!(
            text(&document),
            "Set up\n\nText[1] and more.\n\nSet up\n\n[1] The note.\n"
        );
        assert_eq!(document.anchor_offset("set-up"), Some(0));
        assert_eq!(
            document.anchor_offset("set-up-1"),
            Some(offset_of(&document, "Set up\n\n[1]"))
        );
        let reference = offset_of(&document, "[1] and");
        assert_eq!(
            document.link_at(reference),
            Some(&MarkdownLink::Anchor("footnote-n".to_owned()))
        );
        assert_eq!(
            document.anchor_offset("footnote-n"),
            Some(offset_of(&document, "[1] The"))
        );
        assert_eq!(style_of(&document, "[1] ").inline, MarkdownInline::MARKER);
    }

    #[test]
    fn an_empty_footnote_keeps_its_marker_on_its_own_line() {
        let document = render("Text[^n].\n\n[^n]:\n\nAfter\n");

        assert_eq!(text(&document), "Text[1].\n\n[1] \n\nAfter\n");
        assert_eq!(style_of(&document, "After").inline, MarkdownInline::empty());
    }

    #[test]
    fn nul_characters_render_as_replacement_characters_in_text_and_code() {
        let document = render("a\0b `c\0d`\n\n```\ne\0f\n```\n");

        assert!(!text(&document).contains('\0'), "{:?}", text(&document));
    }

    #[test]
    fn images_show_their_description_and_link_to_their_source() {
        let document = render(
            "![shot](shot.png) [![badge](https://x.dev/b.svg)](https://x.dev) \
             ![](https://x.dev/i.png) ![inline](data:image/png;base64,AA==)\n",
        );
        let link_at = |needle| document.link_at(offset_of(&document, needle));

        assert_eq!(text(&document), "shot badge Image inline\n");
        assert_eq!(
            link_at("shot"),
            Some(&MarkdownLink::File("/docs/notes/shot.png".to_owned()))
        );
        assert_eq!(link_at("badge"), Some(&web("https://x.dev")));
        assert_eq!(link_at("Image"), Some(&web("https://x.dev/i.png")));
        assert_eq!(link_at("inline"), None);
        assert_eq!(style_of(&document, "inline").inline, MarkdownInline::IMAGE);
    }

    #[test]
    fn tables_put_each_row_on_a_line_with_a_strong_head() {
        let document = render("| a | b |\n|---|---|\n| 1 | 2 |\n\nAfter\n");

        assert_eq!(text(&document), "a │ b\n1 │ 2\n\nAfter\n");
        assert_eq!(style_of(&document, "a").inline, MarkdownInline::STRONG);
        assert_eq!(style_of(&document, " │ ").inline, MarkdownInline::MARKER);
        assert_eq!(style_of(&document, "1").inline, MarkdownInline::empty());
    }
}
