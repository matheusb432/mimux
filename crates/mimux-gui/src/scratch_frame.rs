//! The frame around the terminal while the shown tab shows its session's scratch companion. It
//! lies over the terminal's edges, so the grid keeps its columns and rows, and takes no pointer
//! input; `style.css` draws it.

/// A hidden frame to lay over the terminal.
pub(crate) fn new() -> gtk4::Box {
    gtk4::Box::builder()
        .css_classes(["scratch-frame"])
        .can_target(false)
        .can_focus(false)
        .hexpand(true)
        .vexpand(true)
        .visible(false)
        .accessible_role(gtk4::AccessibleRole::Presentation)
        .build()
}
