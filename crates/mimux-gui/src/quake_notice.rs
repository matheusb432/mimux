//! The quake window's notice over the terminal's bottom start corner, just above its tab row: why
//! a request failed, that the server connection dropped, or what the window lacks here. Lying over
//! the terminal rather than in the row, it leaves the tabs their width.

use crate::{motion::Motion, widget_parts::set_class, window_view::FrameNotice};

const MARGIN_PX: i32 = 10;
const WIDTH_CHARS_MAX: i32 = 48;

pub(crate) struct QuakeNotice {
    label: gtk4::Label,
    motion: Motion,
}

impl QuakeNotice {
    pub(crate) fn new() -> Self {
        let label = gtk4::Label::builder()
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::End)
            .margin_start(MARGIN_PX)
            .margin_bottom(MARGIN_PX)
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(WIDTH_CHARS_MAX)
            .can_target(false)
            .css_classes(["quake-notice-card"])
            .build();
        let motion = Motion::rising(&label);
        Self { label, motion }
    }

    /// The notice within the bin its motion moves it in, which the window places.
    pub(crate) fn widget(&self) -> &crate::motion::MotionBin {
        self.motion.widget()
    }

    /// Shows `notice`, or fades the last one out when it is empty.
    pub(crate) fn show(&self, notice: &FrameNotice) {
        if notice.text.is_empty() {
            self.motion.close();
            return;
        }
        set_class(&self.label, "failure", notice.failure);
        self.label.set_label(&notice.text);
        self.motion.open();
    }
}
