//! What the window offers for a file it names: opening it in the desktop's default application
//! for it, and copying its path.

use std::path::Path;

use gtk4::{gio, prelude::*};

/// Opens `path` in its default application, on behalf of `widget`'s window.
pub(crate) fn open_in_app(widget: &impl IsA<gtk4::Widget>, path: &Path) {
    let window = widget.root().and_downcast::<gtk4::Window>();
    let shown = path.display().to_string();
    gtk4::FileLauncher::new(Some(&gio::File::for_path(path))).launch(
        window.as_ref(),
        None::<&gio::Cancellable>,
        move |result| {
            if let Err(error) = result {
                eprintln!("opening {shown} in its default application: {error}");
            }
        },
    );
}

pub(crate) fn copy_path(widget: &impl IsA<gtk4::Widget>, path: &str) {
    widget.clipboard().set_text(path);
}
