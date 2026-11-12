//! The Ask window's slim row above its terminal, naming the conversation it shows, such as
//! `ask · Mimux`, in the colors of the tab row. Dragging the row moves the undecorated window.

use gtk4::pango;

pub(crate) struct AskLabelRow {
    handle: gtk4::WindowHandle,
    label: gtk4::Label,
}

impl AskLabelRow {
    pub(crate) fn new() -> Self {
        let label = gtk4::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .hexpand(true)
            .css_classes(["ask-label"])
            .build();
        let handle = gtk4::WindowHandle::builder()
            .child(&label)
            .css_classes(["ask-label-row"])
            .build();
        Self { handle, label }
    }

    pub(crate) const fn widget(&self) -> &gtk4::WindowHandle {
        &self.handle
    }

    /// Names the shown conversation by `label`, or nothing while none shows.
    pub(crate) fn show(&self, label: &str) {
        if self.label.label() != label {
            self.label.set_label(label);
        }
    }
}
