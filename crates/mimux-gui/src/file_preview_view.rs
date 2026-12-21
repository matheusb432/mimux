//! A file preview's content, without a header or actions around it: highlighted text in a
//! monospace view, Markdown rendered or as source, an image scaled to fit, or a no-preview state
//! offering the file's default application and its path.
//!
//! [`FilePreviewView::show`] takes a preview the reader prepared off the GTK main thread. Link
//! activation in rendered Markdown scrolls to anchors itself and reports web and file links to
//! the view's owner, which can open a linked file in the same view.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gtk4::{gdk, gio, glib, pango, prelude::*};
use mimux_gui::{
    desktop_clock::desktop_clock,
    file_preview::{
        FilePreview, FilePreviewContent, HighlightedText,
        markdown::{
            MarkdownBlock, MarkdownDocument, MarkdownHeadingLevel, MarkdownInline, MarkdownStyle,
        },
    },
    sentence::capitalized,
    session_files::{ReadFileError, ReadFilePreviewError},
    window_shell::status_card::{HostRefusedWork, host_refusal_message},
};
use mimux_models::{
    file_preview::{markdown::MarkdownLink, syntax_tokens::SyntaxTokenClass},
    files::AbsoluteFilePath,
};

use crate::file_actions;

const PAGE_SOURCE: &str = "source";
const PAGE_RENDERED: &str = "rendered";
const PAGE_IMAGE: &str = "image";
const PAGE_STATUS: &str = "status";
const PAGE_UNSUPPORTED: &str = "unsupported";

const TEXT_MARGIN_PX: i32 = 14;
const QUOTE_INDENT_PX: i32 = 18;
const LIST_INDENT_PX: i32 = 22;
/// Deeper nesting keeps this indentation, so a pathological document cannot push text away.
const INDENT_DEPTH_MAX: u8 = 8;
const SUPERSCRIPT_RISE_PANGO: i32 = 4 * pango::SCALE;
const WEIGHT_BOLD: i32 = 700;

const LINK_COLOR: &str = "#7ab4f5";
const DIM_COLOR: &str = "rgba(255, 255, 255, 0.55)";
const QUOTE_COLOR: &str = "rgba(255, 255, 255, 0.72)";
const INLINE_CODE_BACKGROUND: &str = "rgba(255, 255, 255, 0.09)";
const CODE_BLOCK_BACKGROUND: &str = "rgba(255, 255, 255, 0.05)";
const RULE_COLOR: &str = "rgba(255, 255, 255, 0.22)";

/// Which of a Markdown preview's presentations shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkdownMode {
    Rendered,
    Source,
}

/// Receives the web and file links a reader activates; anchors scroll within the view instead.
pub(crate) type FileLinkHandler = Rc<dyn Fn(MarkdownLink)>;

pub(crate) struct FilePreviewView {
    pages: gtk4::Stack,
    source: gtk4::TextView,
    truncated: gtk4::Label,
    rendered: gtk4::TextView,
    picture: gtk4::Picture,
    status: gtk4::Label,
    tags: PreviewTags,
    shown: RefCell<Option<FilePreview>>,
    markdown_mode: Cell<Option<MarkdownMode>>,
    /// Advances with every shown preview, so a late image decode cannot replace a newer one.
    generation: Cell<u64>,
    on_link: FileLinkHandler,
    /// The no-preview state's Open in app, which the view's owner acts on.
    open_in_app: RefCell<Option<gtk4::Button>>,
}

impl FilePreviewView {
    pub(crate) fn new(on_link: FileLinkHandler) -> Rc<Self> {
        let tags = PreviewTags::new();
        let source = text_view(&tags.table);
        let truncated = gtk4::Label::builder()
            .label("Showing the beginning of this file; open it in its app to read the rest.")
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["file-preview-notice"])
            .build();
        let source_page = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        source_page.append(&scrolled(&source));
        source_page.append(&truncated);
        let rendered = text_view(&tags.table);
        let picture = gtk4::Picture::builder()
            .content_fit(gtk4::ContentFit::ScaleDown)
            .can_shrink(true)
            .hexpand(true)
            .vexpand(true)
            .build();
        let status = gtk4::Label::builder()
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .css_classes(["file-preview-status"])
            .build();
        // Only the shown page sets the width, so a narrow card fits the one it shows.
        let pages = gtk4::Stack::builder()
            .hexpand(true)
            .vexpand(true)
            .hhomogeneous(false)
            .css_classes(["file-preview"])
            .build();
        pages.add_named(&source_page, Some(PAGE_SOURCE));
        pages.add_named(&scrolled(&rendered), Some(PAGE_RENDERED));
        pages.add_named(&picture, Some(PAGE_IMAGE));
        pages.add_named(&status, Some(PAGE_STATUS));
        let view = Rc::new(Self {
            pages,
            source,
            truncated,
            rendered,
            picture,
            status,
            tags,
            shown: RefCell::new(None),
            markdown_mode: Cell::new(None),
            generation: Cell::new(0),
            on_link,
            open_in_app: RefCell::new(None),
        });
        view.pages
            .add_named(&view.unsupported_page(), Some(PAGE_UNSUPPORTED));
        view.follow_links();
        view
    }

    pub(crate) const fn widget(&self) -> &gtk4::Stack {
        &self.pages
    }

    /// The no-preview state's Open in app, which does nothing until its owner connects it.
    pub(crate) fn open_in_app_button(&self) -> Option<gtk4::Button> {
        self.open_in_app.borrow().clone()
    }

    /// The shown preview's file size, when it shows `path`.
    pub(crate) fn shown_size_bytes(&self, path: &AbsoluteFilePath) -> Option<u64> {
        self.shown
            .borrow()
            .as_ref()
            .filter(|preview| preview.path() == path)
            .and_then(|preview| u64::try_from(preview.byte_length()).ok())
    }

    pub(crate) fn show_loading(&self) {
        self.show_status("Loading…");
    }

    pub(crate) fn show_failure(&self, error: &ReadFilePreviewError) {
        let status = match error {
            ReadFilePreviewError::Read(ReadFileError::HostUnavailable(unavailable)) => {
                host_refusal_message(
                    unavailable,
                    HostRefusedWork::FileLoad,
                    &jiff::Zoned::now(),
                    desktop_clock(),
                )
            }
            _ => capitalized(&error.to_string()),
        };
        self.show_status(&status);
    }

    /// Shows `preview`, Markdown rendered when it is small enough to render.
    pub(crate) fn show(self: &Rc<Self>, preview: FilePreview) {
        let generation = self.advance();
        match preview.content() {
            FilePreviewContent::Text(text) => {
                self.fill_source(text);
                self.pages.set_visible_child_name(PAGE_SOURCE);
            }
            FilePreviewContent::Markdown(markdown) => {
                self.fill_source(markdown.source());
                let mode = match markdown.rendered() {
                    Some(document) => {
                        let buffer = gtk4::TextBuffer::new(Some(&self.tags.table));
                        fill_rendered(&buffer, document, &self.tags);
                        show_from_start(&self.rendered, &buffer);
                        MarkdownMode::Rendered
                    }
                    None => MarkdownMode::Source,
                };
                self.markdown_mode.set(Some(mode));
                self.pages.set_visible_child_name(match mode {
                    MarkdownMode::Rendered => PAGE_RENDERED,
                    MarkdownMode::Source => PAGE_SOURCE,
                });
            }
            FilePreviewContent::Image(bytes) => {
                self.pages.set_visible_child_name(PAGE_IMAGE);
                self.decode_image(generation, bytes.clone());
            }
            FilePreviewContent::Unsupported => {
                self.pages.set_visible_child_name(PAGE_UNSUPPORTED);
            }
        }
        self.shown.replace(Some(preview));
    }

    /// The shown Markdown preview's mode; `None` for other previews.
    pub(crate) fn markdown_mode(&self) -> Option<MarkdownMode> {
        self.markdown_mode.get()
    }

    /// Switches a shown Markdown preview's mode; a document too large to render says so in
    /// rendered mode. Other previews ignore it.
    pub(crate) fn set_markdown_mode(&self, mode: MarkdownMode) {
        if self.markdown_mode.get().is_none() {
            return;
        }
        self.markdown_mode.set(Some(mode));
        let renderable = self.shown.borrow().as_ref().is_some_and(|preview| {
            matches!(preview.content(), FilePreviewContent::Markdown(markdown) if markdown.rendered().is_some())
        });
        match (mode, renderable) {
            (MarkdownMode::Source, _) => self.pages.set_visible_child_name(PAGE_SOURCE),
            (MarkdownMode::Rendered, true) => self.pages.set_visible_child_name(PAGE_RENDERED),
            (MarkdownMode::Rendered, false) => {
                self.status
                    .set_label("This document is too large to render; its source still shows.");
                self.pages.set_visible_child_name(PAGE_STATUS);
            }
        }
    }

    fn show_status(&self, message: &str) {
        self.advance();
        self.shown.replace(None);
        self.status.set_label(message);
        self.pages.set_visible_child_name(PAGE_STATUS);
    }

    /// Forgets the previous preview's content, returning the new preview's generation.
    fn advance(&self) -> u64 {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.markdown_mode.set(None);
        self.source.buffer().set_text("");
        self.rendered.buffer().set_text("");
        self.truncated.set_visible(false);
        self.picture.set_paintable(None::<&gdk::Paintable>);
        generation
    }

    /// Inserts the text whole, then colors it walking one iterator forward, which takes about a
    /// third of the time inserting it piece by piece took for 512 KiB of highlighted source.
    fn fill_source(&self, text: &HighlightedText) {
        let shown = text.shown();
        let buffer = gtk4::TextBuffer::new(Some(&self.tags.table));
        buffer.set_text(&shown.text);
        let mut at = buffer.start_iter();
        let mut at_chars = 0;
        for (chars, class) in shown.classes {
            let (Ok(gap), Ok(length)) = (
                i32::try_from(chars.start - at_chars),
                i32::try_from(chars.len()),
            ) else {
                break;
            };
            at.forward_chars(gap);
            let mut end = at;
            end.forward_chars(length);
            buffer.apply_tag(&self.tags.syntax(class), &at, &end);
            at = end;
            at_chars = chars.end;
        }
        buffer.apply_tag(&self.tags.source, &buffer.start_iter(), &buffer.end_iter());
        self.truncated.set_visible(text.is_truncated());
        show_from_start(&self.source, &buffer);
    }

    /// Decodes on a blocking worker, since large images take long enough to stall drawing.
    fn decode_image(self: &Rc<Self>, generation: u64, bytes: bytes::Bytes) {
        let view = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let decoded = gio::spawn_blocking(move || {
                gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes))
            })
            .await;
            let Some(view) = view.upgrade() else {
                return;
            };
            if view.generation.get() != generation {
                return;
            }
            match decoded {
                Ok(Ok(texture)) => view.picture.set_paintable(Some(&texture)),
                Ok(Err(error)) => {
                    eprintln!("decoding an image preview: {error}");
                    view.pages.set_visible_child_name(PAGE_UNSUPPORTED);
                }
                Err(_) => view.pages.set_visible_child_name(PAGE_UNSUPPORTED),
            }
        });
    }

    fn unsupported_page(self: &Rc<Self>) -> gtk4::Box {
        let message = gtk4::Label::builder()
            .label("No preview for this file")
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .css_classes(["title-4"])
            .build();
        let open = gtk4::Button::builder()
            .label("Open in app")
            .css_classes(["pill", "suggested-action"])
            .build();
        let copy = gtk4::Button::builder()
            .label("Copy path")
            .css_classes(["pill"])
            .build();
        let view = Rc::downgrade(self);
        copy.connect_clicked(move |button| {
            let Some(view) = view.upgrade() else {
                return;
            };
            if let Some(preview) = view.shown.borrow().as_ref() {
                file_actions::copy_path(button, preview.path().as_str());
            }
        });
        // Side by side, or one above the other in a card too narrow for both.
        let actions = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .max_children_per_line(2)
            .column_spacing(8)
            .row_spacing(8)
            .halign(gtk4::Align::Center)
            .build();
        for button in [&open, &copy] {
            let child = gtk4::FlowBoxChild::builder()
                .focusable(false)
                .child(button)
                .build();
            actions.append(&child);
        }
        self.open_in_app.replace(Some(open));
        let page = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(14)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .css_classes(["file-preview-unsupported"])
            .build();
        page.append(&message);
        page.append(&actions);
        page
    }

    /// Follows a link on a primary click that selected nothing, and shows the pointer over links.
    fn follow_links(self: &Rc<Self>) {
        let click = gtk4::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .build();
        let view = Rc::downgrade(self);
        click.connect_released(move |_, _, x, y| {
            if let Some(view) = view.upgrade()
                && !view.rendered.buffer().has_selection()
                && let Some(link) = view.link_at(x, y)
            {
                view.follow(link);
            }
        });
        self.rendered.add_controller(click);
        let motion = gtk4::EventControllerMotion::new();
        let view = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(view) = view.upgrade() {
                view.point_at(x, y);
            }
        });
        self.rendered.add_controller(motion);
    }

    fn point_at(&self, x: f64, y: f64) {
        let cursor = if self.link_at(x, y).is_some() {
            "pointer"
        } else {
            "text"
        };
        self.rendered.set_cursor_from_name(Some(cursor));
    }

    fn link_at(&self, x: f64, y: f64) -> Option<MarkdownLink> {
        // Truncating to whole pixels is how GTK maps pointer positions to buffer locations.
        #[allow(clippy::cast_possible_truncation)]
        let (x, y) =
            self.rendered
                .window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let offset = self.rendered.iter_at_location(x, y)?.offset();
        let shown = self.shown.borrow();
        let FilePreviewContent::Markdown(markdown) = shown.as_ref()?.content() else {
            return None;
        };
        markdown
            .rendered()?
            .link_at(usize::try_from(offset).ok()?)
            .cloned()
    }

    fn follow(&self, link: MarkdownLink) {
        let MarkdownLink::Anchor(anchor) = &link else {
            (self.on_link)(link);
            return;
        };
        let offset = {
            let shown = self.shown.borrow();
            let Some(FilePreviewContent::Markdown(markdown)) =
                shown.as_ref().map(FilePreview::content)
            else {
                return;
            };
            markdown
                .rendered()
                .and_then(|document| document.anchor_offset(anchor))
        };
        let Some(offset) = offset.and_then(|offset| i32::try_from(offset).ok()) else {
            return;
        };
        let buffer = self.rendered.buffer();
        let mark = buffer.create_mark(None, &buffer.iter_at_offset(offset), true);
        self.rendered.scroll_to_mark(&mark, 0.0, true, 0.0, 0.0);
        buffer.delete_mark(&mark);
    }
}

fn text_view(table: &gtk4::TextTagTable) -> gtk4::TextView {
    gtk4::TextView::builder()
        .buffer(&gtk4::TextBuffer::new(Some(table)))
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(TEXT_MARGIN_PX)
        .right_margin(TEXT_MARGIN_PX)
        .top_margin(TEXT_MARGIN_PX)
        .bottom_margin(TEXT_MARGIN_PX)
        .css_classes(["file-preview-text"])
        .build()
}

fn scrolled(view: &gtk4::TextView) -> gtk4::ScrolledWindow {
    gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .hexpand(true)
        .vexpand(true)
        .child(view)
        .build()
}

/// Shows `buffer` in `view` from its start. A filled buffer replaces the shown one, since filling
/// the shown buffer of a view that has not yet been laid out leaves it scrolled to the end.
fn show_from_start(view: &gtk4::TextView, buffer: &gtk4::TextBuffer) {
    buffer.place_cursor(&buffer.start_iter());
    view.set_buffer(Some(buffer));
}

pub(crate) fn fill_rendered(
    buffer: &gtk4::TextBuffer,
    document: &MarkdownDocument,
    tags: &PreviewTags,
) {
    let mut end = buffer.end_iter();
    let mut applied = Vec::new();
    for run in document.runs() {
        tags.markdown(run.style, &mut applied);
        let applied = applied.iter().collect::<Vec<_>>();
        buffer.insert_with_tags(&mut end, &run.text, &applied);
    }
}

/// The tags both text views share, created once in priority order: later tags win where they
/// overlap, so links and syntax colors show inside quotes. The task picker's preview draws
/// Markdown with them too.
pub(crate) struct PreviewTags {
    table: gtk4::TextTagTable,
    /// Source text's monospace font, which the theme's `monospace` class may not provide.
    source: gtk4::TextTag,
    quote: gtk4::TextTag,
    headings: [gtk4::TextTag; 6],
    code_block: gtk4::TextTag,
    rule: gtk4::TextTag,
    emphasis: gtk4::TextTag,
    strong: gtk4::TextTag,
    strikethrough: gtk4::TextTag,
    code: gtk4::TextTag,
    image: gtk4::TextTag,
    superscript: gtk4::TextTag,
    marker: gtk4::TextTag,
    link: gtk4::TextTag,
    /// Syntax colors, created as text first needs them, so they win over every other tag.
    syntax: RefCell<HashMap<SyntaxTokenClass, gtk4::TextTag>>,
    /// Left margins by quote and list depth, created as documents nest.
    indents: RefCell<HashMap<(u8, u8), gtk4::TextTag>>,
}

impl PreviewTags {
    pub(crate) fn new() -> Self {
        let table = gtk4::TextTagTable::new();
        let add = |tag: gtk4::TextTag| {
            table.add(&tag);
            tag
        };
        let source = add(gtk4::TextTag::builder().family("monospace").build());
        let quote = add(gtk4::TextTag::builder().foreground(QUOTE_COLOR).build());
        let headings = [1.6, 1.4, 1.25, 1.12, 1.0, 0.92].map(|scale| {
            add(gtk4::TextTag::builder()
                .scale(scale)
                .weight(WEIGHT_BOLD)
                .build())
        });
        let code_block = add(gtk4::TextTag::builder()
            .family("monospace")
            .paragraph_background(CODE_BLOCK_BACKGROUND)
            .build());
        let rule = add(gtk4::TextTag::builder()
            .size_points(2.0)
            .paragraph_background(RULE_COLOR)
            .build());
        let emphasis = add(gtk4::TextTag::builder().style(pango::Style::Italic).build());
        let strong = add(gtk4::TextTag::builder().weight(WEIGHT_BOLD).build());
        let strikethrough = add(gtk4::TextTag::builder().strikethrough(true).build());
        let code = add(gtk4::TextTag::builder()
            .family("monospace")
            .background(INLINE_CODE_BACKGROUND)
            .build());
        let image = add(gtk4::TextTag::builder().style(pango::Style::Italic).build());
        let superscript = add(gtk4::TextTag::builder()
            .rise(SUPERSCRIPT_RISE_PANGO)
            .scale(0.8)
            .build());
        let marker = add(gtk4::TextTag::builder().foreground(DIM_COLOR).build());
        let link = add(gtk4::TextTag::builder()
            .foreground(LINK_COLOR)
            .underline(pango::Underline::Single)
            .build());
        Self {
            table,
            source,
            quote,
            headings,
            code_block,
            rule,
            emphasis,
            strong,
            strikethrough,
            code,
            image,
            superscript,
            marker,
            link,
            syntax: RefCell::default(),
            indents: RefCell::default(),
        }
    }

    pub(crate) const fn table(&self) -> &gtk4::TextTagTable {
        &self.table
    }

    fn syntax(&self, class: SyntaxTokenClass) -> gtk4::TextTag {
        self.syntax
            .borrow_mut()
            .entry(class)
            .or_insert_with(|| {
                let tag = gtk4::TextTag::builder()
                    .foreground(syntax_color(class))
                    .build();
                self.table.add(&tag);
                tag
            })
            .clone()
    }

    /// Replaces `applied` with the tags that draw `style`.
    fn markdown(&self, style: MarkdownStyle, applied: &mut Vec<gtk4::TextTag>) {
        applied.clear();
        if let Some(indent) = self.indent(style.quote_depth, style.list_depth) {
            applied.push(indent);
        }
        if style.quote_depth > 0 {
            applied.push(self.quote.clone());
        }
        let block = match style.block {
            MarkdownBlock::Paragraph => None,
            MarkdownBlock::Heading(level) => Some(&self.headings[heading_index(level)]),
            MarkdownBlock::Code => Some(&self.code_block),
            MarkdownBlock::Rule => Some(&self.rule),
        };
        applied.extend(block.cloned());
        for (flag, tag) in [
            (MarkdownInline::EMPHASIS, &self.emphasis),
            (MarkdownInline::STRONG, &self.strong),
            (MarkdownInline::STRIKETHROUGH, &self.strikethrough),
            (MarkdownInline::CODE, &self.code),
            (MarkdownInline::IMAGE, &self.image),
            (MarkdownInline::SUPERSCRIPT, &self.superscript),
            (MarkdownInline::MARKER, &self.marker),
            (MarkdownInline::LINK, &self.link),
        ] {
            if style.inline.contains(flag) {
                applied.push(tag.clone());
            }
        }
        if let Some(class) = style.syntax {
            applied.push(self.syntax(class));
        }
    }

    fn indent(&self, quote_depth: u8, list_depth: u8) -> Option<gtk4::TextTag> {
        let depths = (
            quote_depth.min(INDENT_DEPTH_MAX),
            list_depth.min(INDENT_DEPTH_MAX),
        );
        if depths == (0, 0) {
            return None;
        }
        let tag = self
            .indents
            .borrow_mut()
            .entry(depths)
            .or_insert_with(|| {
                let margin = TEXT_MARGIN_PX
                    + i32::from(depths.0) * QUOTE_INDENT_PX
                    + i32::from(depths.1) * LIST_INDENT_PX;
                let tag = gtk4::TextTag::builder().left_margin(margin).build();
                self.table.add(&tag);
                // Margins sit below every other tag, which never set one.
                tag.set_priority(0);
                tag
            })
            .clone();
        Some(tag)
    }
}

/// Colors chosen for the window's dark style, after the browser's default syntax theme.
const fn syntax_color(class: SyntaxTokenClass) -> &'static str {
    match class {
        SyntaxTokenClass::Keyword => "#ffad66",
        SyntaxTokenClass::String => "#d5ff80",
        SyntaxTokenClass::Comment => "#8a96a8",
        SyntaxTokenClass::Type => "#73d0ff",
        SyntaxTokenClass::Function => "#ffd173",
        SyntaxTokenClass::Number | SyntaxTokenClass::Constant => "#dfbfff",
        SyntaxTokenClass::Operator => "#f29e74",
        SyntaxTokenClass::Tag => "#5ccfe6",
        SyntaxTokenClass::Variable => "#f28779",
    }
}

const fn heading_index(level: MarkdownHeadingLevel) -> usize {
    match level {
        MarkdownHeadingLevel::H1 => 0,
        MarkdownHeadingLevel::H2 => 1,
        MarkdownHeadingLevel::H3 => 2,
        MarkdownHeadingLevel::H4 => 3,
        MarkdownHeadingLevel::H5 => 4,
        MarkdownHeadingLevel::H6 => 5,
    }
}
