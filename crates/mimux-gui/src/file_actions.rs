//! What the window offers for a file it names: opening it in the desktop's default application
//! for it, showing it in its folder, opening a web link, and copying its path to the desktop's
//! clipboard.

use std::path::Path;

use gtk4::{gio, glib, prelude::*};

use crate::desktop_clipboard::{self, DesktopSelection};

/// Opens `path` in its default application, on behalf of `widget`'s window; `on_failure` receives
/// why it did not open, unless the user dismissed the desktop's application chooser.
pub(crate) fn open_in_app(
    widget: &impl IsA<gtk4::Widget>,
    path: &Path,
    on_failure: impl FnOnce(glib::Error) + 'static,
) {
    let window = widget.root().and_downcast::<gtk4::Window>();
    gtk4::FileLauncher::new(Some(&gio::File::for_path(path))).launch(
        window.as_ref(),
        None::<&gio::Cancellable>,
        move |result| report_failure(result, on_failure),
    );
}

/// Opens the desktop's file manager on the folder holding `path` with `path` selected, on behalf of
/// `widget`'s window; `on_failure` receives why it did not open.
pub(crate) fn open_containing_folder(
    widget: &impl IsA<gtk4::Widget>,
    path: &Path,
    on_failure: impl FnOnce(glib::Error) + 'static,
) {
    let window = widget.root().and_downcast::<gtk4::Window>();
    gtk4::FileLauncher::new(Some(&gio::File::for_path(path))).open_containing_folder(
        window.as_ref(),
        None::<&gio::Cancellable>,
        move |result| report_failure(result, on_failure),
    );
}

/// Opens `uri` in the desktop's browser, on behalf of `widget`'s window; `on_failure` receives why
/// it did not open, unless the user dismissed the desktop's chooser.
pub(crate) fn open_web_link(
    widget: &impl IsA<gtk4::Widget>,
    uri: &str,
    on_failure: impl FnOnce(glib::Error) + 'static,
) {
    let window = widget.root().and_downcast::<gtk4::Window>();
    gtk4::UriLauncher::new(uri).launch(window.as_ref(), None::<&gio::Cancellable>, move |result| {
        report_failure(result, on_failure);
    });
}

pub(crate) fn copy_path(widget: &impl IsA<gtk4::Widget>, path: &str) {
    desktop_clipboard::write_text(widget, DesktopSelection::Clipboard, path.to_owned());
}

fn report_failure(result: Result<(), glib::Error>, on_failure: impl FnOnce(glib::Error)) {
    match result {
        Ok(()) => {}
        Err(error)
            if error.matches(gtk4::DialogError::Dismissed)
                || error.matches(gtk4::DialogError::Cancelled) => {}
        Err(error) => on_failure(error),
    }
}
