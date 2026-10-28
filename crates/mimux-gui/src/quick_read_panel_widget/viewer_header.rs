//! The chosen editor-tab header and its file actions.

use std::path::Path;

use gtk4::{pango, prelude::*};
use mimux_gui::file_preview::{FilePreview, FilePreviewContent};
use mimux_models::{
    file_preview::{DocumentFormat, FilePreviewKind},
    files::AbsoluteFilePath,
};

use crate::file_preview_view::MarkdownMode;

pub(super) struct ViewerHeader {
    root: gtk4::Box,
    filename: gtk4::Label,
    icon: gtk4::Image,
    path: gtk4::Label,
    metadata: gtk4::Label,
    modes: gtk4::Box,
    pub(super) back: gtk4::Button,
    pub(super) close: gtk4::Button,
    pub(super) rendered: gtk4::ToggleButton,
    pub(super) source: gtk4::ToggleButton,
    pub(super) open: gtk4::Button,
    pub(super) copy: gtk4::Button,
}

impl ViewerHeader {
    pub(super) fn new() -> Self {
        let back = icon_button("go-previous-symbolic", "Back to recent files");
        let close = icon_button("window-close-symbolic", "Close recent files");
        let open = icon_button("adw-external-link-symbolic", "Open in app");
        let copy = icon_button("edit-copy-symbolic", "Copy path");
        let rendered = mode_button("Rendered");
        rendered.set_icon_name("view-reveal-symbolic");
        let source = mode_button("Source");
        source.set_child(Some(
            &gtk4::Label::builder()
                .label("<>")
                .css_classes(["quick-read-source-icon"])
                .build(),
        ));
        let modes = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(2)
            .visible(false)
            .css_classes(["quick-read-modes"])
            .build();
        modes.append(&rendered);
        modes.append(&source);
        let filename = gtk4::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["quick-read-filename"])
            .build();
        let icon = gtk4::Image::new();
        let tab = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .valign(gtk4::Align::End)
            .css_classes(["quick-read-editor-tab"])
            .build();
        tab.append(&icon);
        tab.append(&filename);
        let gap = gtk4::Box::builder().hexpand(true).build();
        let tabs = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(2)
            .css_classes(["quick-read-editor-tabs"])
            .build();
        tabs.append(&back);
        tabs.append(&tab);
        tabs.append(&gap);
        tabs.append(&modes);
        tabs.append(&open);
        tabs.append(&copy);
        tabs.append(&close);
        let path = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Start)
            .selectable(true)
            .css_classes(["quick-read-path"])
            .build();
        let metadata = gtk4::Label::builder()
            .css_classes(["quick-read-metadata"])
            .build();
        let bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["quick-read-path-bar"])
            .build();
        bar.append(&path);
        bar.append(&metadata);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        root.append(&tabs);
        root.append(&bar);
        Self {
            root,
            filename,
            icon,
            path,
            metadata,
            modes,
            back,
            close,
            rendered,
            source,
            open,
            copy,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn show_path(&self, path: &AbsoluteFilePath) {
        let name = path
            .as_path()
            .file_name()
            .unwrap_or(path.as_path().as_os_str())
            .to_string_lossy();
        self.filename.set_label(&name);
        self.filename.set_tooltip_text(Some(&name));
        self.icon.set_icon_name(Some(file_icon(path.as_path())));
        self.path.set_label(path.as_str());
        self.path.set_tooltip_text(Some(path.as_str()));
        self.metadata.set_label("");
        self.show_mode(None);
    }

    pub(super) fn show_metadata(&self, preview: &FilePreview) {
        let kind = match preview.content() {
            FilePreviewContent::Markdown(_) => "Markdown",
            FilePreviewContent::Image(_) => "Image",
            FilePreviewContent::Text(_) => {
                match FilePreviewKind::from_path(preview.path().as_str()) {
                    FilePreviewKind::Document(DocumentFormat::Html) => "HTML",
                    _ => "Text",
                }
            }
            FilePreviewContent::Unsupported => "File",
        };
        self.metadata
            .set_label(&format!("{kind} · {} bytes", preview.byte_length()));
    }

    pub(super) fn show_mode(&self, mode: Option<MarkdownMode>) {
        self.modes.set_visible(mode.is_some());
        self.rendered
            .set_active(mode == Some(MarkdownMode::Rendered));
        self.source.set_active(mode == Some(MarkdownMode::Source));
    }
}

pub(super) fn icon_button(icon: &str, label: &str) -> gtk4::Button {
    let button = gtk4::Button::builder()
        .icon_name(icon)
        .tooltip_text(label)
        .css_classes(["flat", "quick-read-icon-button"])
        .build();
    button.update_property(&[gtk4::accessible::Property::Label(label)]);
    button
}

fn mode_button(label: &str) -> gtk4::ToggleButton {
    let button = gtk4::ToggleButton::builder()
        .tooltip_text(label)
        .css_classes(["flat", "quick-read-icon-button"])
        .build();
    button.update_property(&[gtk4::accessible::Property::Label(label)]);
    button
}

pub(super) fn file_icon(path: &Path) -> &'static str {
    match FilePreviewKind::from_path(&path.to_string_lossy()) {
        FilePreviewKind::Image => "image-x-generic-symbolic",
        FilePreviewKind::Audio => "audio-x-generic-symbolic",
        FilePreviewKind::Document(_) => "x-office-document-symbolic",
        FilePreviewKind::Text => "text-x-generic-symbolic",
    }
}
