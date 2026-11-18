//! The chosen editor-tab header and its file actions, and the folder tree's header.

use std::path::Path;

use gtk4::{pango, prelude::*};
use mimux_gui::{
    file_preview::{FilePreview, FilePreviewContent},
    file_viewer::FileNotice,
};
use mimux_models::{
    file_preview::{DocumentFormat, FilePreviewKind},
    files::AbsoluteFilePath,
};

use crate::{
    file_preview_view::MarkdownMode,
    widget_parts::{keycap, set_class},
};

const SHELL_ICON: &str = "utilities-terminal-symbolic";
const SHELL_LABEL: &str = "Open shell here";

pub(super) struct ViewerHeader {
    root: gtk4::Box,
    filename: gtk4::Label,
    icon: gtk4::Image,
    path: gtk4::Label,
    /// What happens to the shown file beyond the preview, such as copying it from its host.
    notice: gtk4::Label,
    metadata: gtk4::Label,
    modes: gtk4::Box,
    pub(super) escape: EscapeHint,
    pub(super) back: gtk4::Button,
    pub(super) close: gtk4::Button,
    pub(super) rendered: gtk4::ToggleButton,
    pub(super) source: gtk4::ToggleButton,
    pub(super) open: gtk4::Button,
    /// Shows the file in its folder in the desktop's file manager.
    pub(super) folder: gtk4::Button,
    pub(super) copy: gtk4::Button,
    /// Opens a shell in the file's folder on its session's machine.
    pub(super) shell: gtk4::Button,
}

impl ViewerHeader {
    pub(super) fn new() -> Self {
        let back = icon_button("go-previous-symbolic", "Back");
        let close = icon_button("window-close-symbolic", "Close");
        let open = icon_button("adw-external-link-symbolic", "Open in app");
        let folder = icon_button("folder-open-symbolic", "Open folder");
        let copy = icon_button("edit-copy-symbolic", "Copy path");
        let shell = icon_button(SHELL_ICON, SHELL_LABEL);
        let rendered = mode_button("Rendered");
        rendered.set_icon_name("view-reveal-symbolic");
        let source = mode_button("Source");
        source.set_child(Some(
            &gtk4::Label::builder()
                .label("<>")
                .css_classes(["file-viewer-source-icon"])
                .build(),
        ));
        let modes = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(2)
            .visible(false)
            .css_classes(["file-viewer-modes"])
            .build();
        modes.append(&rendered);
        modes.append(&source);
        let filename = gtk4::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["file-viewer-filename"])
            .build();
        let icon = gtk4::Image::new();
        let tab = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .valign(gtk4::Align::End)
            .css_classes(["file-viewer-editor-tab"])
            .build();
        tab.append(&icon);
        tab.append(&filename);
        let gap = gtk4::Box::builder().hexpand(true).build();
        let escape = EscapeHint::new();
        let tabs = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(2)
            .css_classes(["file-viewer-editor-tabs"])
            .build();
        let actions = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(2)
            .build();
        actions.append(escape.widget());
        actions.append(&modes);
        actions.append(&open);
        actions.append(&folder);
        actions.append(&shell);
        actions.append(&copy);
        tabs.append(&back);
        tabs.append(&tab);
        tabs.append(&gap);
        tabs.append(&sideways(&actions));
        tabs.append(&close);
        let path = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Start)
            .selectable(true)
            .css_classes(["file-viewer-path"])
            .build();
        let notice = notice_label();
        let metadata = gtk4::Label::builder()
            .css_classes(["file-viewer-metadata"])
            .build();
        let bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["file-viewer-path-bar"])
            .build();
        bar.append(&path);
        bar.append(&notice);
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
            notice,
            metadata,
            modes,
            escape,
            back,
            close,
            rendered,
            source,
            open,
            folder,
            copy,
            shell,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Has `narrow` hide the Esc hint, the file's kind and size, and the tab's name, which the
    /// path below ends with, so the actions and the path keep their room.
    pub(super) fn narrow_with(&self, narrow: &libadwaita::Breakpoint) {
        for part in [
            self.escape.widget().upcast_ref::<gtk4::Widget>(),
            self.metadata.upcast_ref(),
            self.filename.upcast_ref(),
        ] {
            narrow.add_setter(part, "visible", Some(&false.to_value()));
        }
    }

    pub(super) fn show_path(&self, path: &AbsoluteFilePath) {
        let name = file_name(path);
        self.filename.set_label(&name);
        self.filename.set_tooltip_text(Some(&name));
        self.icon.set_icon_name(Some(file_icon(path.as_path())));
        self.path.set_label(path.as_str());
        self.path.set_tooltip_text(Some(path.as_str()));
        self.metadata.set_label("");
        self.show_mode(None);
    }

    pub(super) fn show_notice(&self, notice: Option<&FileNotice>) {
        let Some(notice) = notice else {
            self.notice.set_visible(false);
            return;
        };
        let (text, failed) = match notice {
            FileNotice::Copying(host) => (format!("Copying from {}…", host.as_ref()), false),
            FileNotice::Failed(message) => (message.clone(), true),
        };
        set_class(&self.notice, "failed", failed);
        self.notice.set_label(&text);
        self.notice.set_tooltip_text(Some(&text));
        self.notice.set_visible(true);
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

/// `actions` at their natural width, scrolling sideways in a card narrower than they are.
fn sideways(actions: &gtk4::Box) -> gtk4::ScrolledWindow {
    gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(true)
        .child(actions)
        .build()
}

/// The folder tree's header: the folder's name and path and its actions.
pub(super) struct TreeHeader {
    root: gtk4::Box,
    name: gtk4::Label,
    path: gtk4::Label,
    /// Why Open in app did not open the folder.
    failure: gtk4::Label,
    pub(super) escape: EscapeHint,
    pub(super) open: gtk4::Button,
    pub(super) copy: gtk4::Button,
    /// Opens a shell in the folder on its session's machine.
    pub(super) shell: gtk4::Button,
    pub(super) close: gtk4::Button,
}

impl TreeHeader {
    pub(super) fn new() -> Self {
        let name = gtk4::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["file-viewer-folder-name"])
            .build();
        let path = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Start)
            .selectable(true)
            .css_classes(["file-viewer-path"])
            .build();
        let failure = notice_label();
        failure.add_css_class("failed");
        let escape = EscapeHint::new();
        let open = icon_button("adw-external-link-symbolic", "Open in app");
        let copy = icon_button("edit-copy-symbolic", "Copy path");
        let shell = icon_button(SHELL_ICON, SHELL_LABEL);
        let close = icon_button("window-close-symbolic", "Close");
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["file-viewer-folder-heading"])
            .build();
        let actions = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .build();
        actions.append(escape.widget());
        actions.append(&open);
        actions.append(&shell);
        actions.append(&copy);
        root.append(&name);
        root.append(&path);
        root.append(&failure);
        root.append(&sideways(&actions));
        root.append(&close);
        Self {
            root,
            name,
            path,
            failure,
            escape,
            open,
            copy,
            shell,
            close,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Has `narrow` hide the Esc hint and the folder's path, whose tooltip stays on its name, and
    /// draw the heading's parts closer together.
    pub(super) fn narrow_with(&self, narrow: &libadwaita::Breakpoint) {
        narrow.add_setter(self.escape.widget(), "visible", Some(&false.to_value()));
        narrow.add_setter(&self.path, "visible", Some(&false.to_value()));
        narrow.add_setter(&self.root, "spacing", Some(&4.to_value()));
    }

    pub(super) fn show_folder(&self, folder: &AbsoluteFilePath) {
        self.name.set_label(&file_name(folder));
        self.name.set_tooltip_text(Some(folder.as_str()));
        self.path.set_label(folder.as_str());
        self.path.set_tooltip_text(Some(folder.as_str()));
        self.failure.set_visible(false);
    }

    pub(super) fn show_failure(&self, text: &str) {
        self.failure.set_label(text);
        self.failure.set_tooltip_text(Some(text));
        self.failure.set_visible(true);
    }
}

/// A short line beside a path that says what happens to it, hidden until it has something to
/// say.
fn notice_label() -> gtk4::Label {
    gtk4::Label::builder()
        .visible(false)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(["file-viewer-notice"])
        .build()
}

/// Says where Esc goes: `Esc` on a keycap, then `back to` the session or folder.
pub(super) struct EscapeHint {
    root: gtk4::Box,
    destination: gtk4::Label,
}

impl EscapeHint {
    fn new() -> Self {
        let destination = gtk4::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(24)
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .valign(gtk4::Align::Center)
            .css_classes(["file-viewer-escape"])
            .build();
        root.append(&keycap("Esc"));
        root.append(&destination);
        Self { root, destination }
    }

    const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn show(&self, destination: &str) {
        self.destination
            .set_label(&format!("back to {destination}"));
    }
}

pub(super) fn icon_button(icon: &str, label: &str) -> gtk4::Button {
    let button = gtk4::Button::builder()
        .icon_name(icon)
        .tooltip_text(label)
        .css_classes(["flat", "file-viewer-icon-button"])
        .build();
    button.update_property(&[gtk4::accessible::Property::Label(label)]);
    button
}

fn mode_button(label: &str) -> gtk4::ToggleButton {
    let button = gtk4::ToggleButton::builder()
        .tooltip_text(label)
        .css_classes(["flat", "file-viewer-icon-button"])
        .build();
    button.update_property(&[gtk4::accessible::Property::Label(label)]);
    button
}

pub(super) fn file_name(path: &AbsoluteFilePath) -> String {
    path.as_path()
        .file_name()
        .unwrap_or(path.as_path().as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub(super) fn file_icon(path: &Path) -> &'static str {
    match FilePreviewKind::from_path(&path.to_string_lossy()) {
        FilePreviewKind::Image => "image-x-generic-symbolic",
        FilePreviewKind::Audio => "audio-x-generic-symbolic",
        FilePreviewKind::Document(_) => "x-office-document-symbolic",
        FilePreviewKind::Text => "text-x-generic-symbolic",
    }
}
