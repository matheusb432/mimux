//! The terminal background the content area shows while no session tab's terminal is there,
//! under the session palette, with a line saying why when the window has one to say.

use gtk4::prelude::*;

pub(crate) struct EmptyPage {
    page: gtk4::Box,
    explanation: gtk4::Label,
}

impl EmptyPage {
    pub(crate) fn new() -> Self {
        let explanation = gtk4::Label::builder()
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .vexpand(true)
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .css_classes(["empty-page-explanation"])
            .visible(false)
            .build();
        let page = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["empty-page"])
            .build();
        page.append(&explanation);
        Self { page, explanation }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.page
    }

    /// Says `explanation` in the page's middle whenever it shows.
    pub(crate) fn explain(&self, explanation: &str) {
        self.explanation.set_label(explanation);
        self.explanation.set_visible(!explanation.is_empty());
    }
}
