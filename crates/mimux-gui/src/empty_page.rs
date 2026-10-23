//! The terminal background the content area shows while no session tab's terminal is there,
//! under the session palette.

pub(crate) struct EmptyPage {
    page: gtk4::Box,
}

impl EmptyPage {
    pub(crate) fn new() -> Self {
        let page = gtk4::Box::builder()
            .hexpand(true)
            .vexpand(true)
            .css_classes(["empty-page"])
            .build();
        Self { page }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.page
    }
}
