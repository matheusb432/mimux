//! A tab terminal's clipboard requests, answered on a widget's display: the standard clipboard,
//! and the primary selection that finished selections and middle clicks use. Copies go through
//! [the desktop's clipboard](crate::desktop_clipboard) and pastes read GTK's. Pastes that could
//! run commands wait for the user's confirmation in a dialog, as Ghostty's
//! `clipboard-paste-protection` asks.

use gtk4::{glib, prelude::*};
use libadwaita::prelude::*;
use mimux_gui::tab_terminal::{ClipboardRequest, PasteRisk, UserInput, UserInputSender};
use mimux_terminal_engine::ClipboardDestination;

use crate::{
    desktop_clipboard::{self, DesktopSelection},
    overlay_layer,
};

const PASTE_RESPONSE: &str = "paste";
const CANCEL_RESPONSE: &str = "cancel";
/// The confirmation dialog shows the pasted text in a box at most this tall, in logical pixels.
const PASTE_PREVIEW_HEIGHT_MAX: i32 = 240;

/// Answers `request` on `widget`'s display; paste answers reach `input`, the asking terminal.
pub(crate) fn handle(
    widget: &impl IsA<gtk4::Widget>,
    input: UserInputSender,
    request: ClipboardRequest,
) {
    match request {
        ClipboardRequest::Write(write) => {
            // A clear leaves empty text, so it keeps its place among the copies around it.
            desktop_clipboard::write_text(
                widget,
                DesktopSelection::from_destination(write.destination),
                write.text.unwrap_or_default(),
            );
        }
        ClipboardRequest::Paste(source) => {
            paste(widget, source, input);
        }
        ClipboardRequest::ConfirmPaste { text, risk } => confirm_paste(widget, text, risk, input),
    }
}

/// Reads `source`'s text and pastes it into the terminal behind `input`; returns whether the
/// clipboard offers text, as Ghostty's `performable:` paste bindings ask, since a clipboard
/// without text pastes nothing.
pub(crate) fn paste(
    widget: &impl IsA<gtk4::Widget>,
    source: ClipboardDestination,
    input: UserInputSender,
) -> bool {
    let clipboard = DesktopSelection::from_destination(source).gtk_clipboard(widget);
    if !clipboard.formats().contains_type(glib::Type::STRING) {
        return false;
    }
    glib::spawn_future_local(async move {
        let text = match clipboard.read_text_future().await {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(error) => {
                eprintln!("reading the clipboard failed: {error}");
                return;
            }
        };
        send(
            &input,
            UserInput::Paste {
                text: text.into(),
                confirmed: false,
            },
        );
    });
    true
}

/// Shows `text` with the risk it holds and pastes it confirmed once the user chooses Paste.
fn confirm_paste(
    widget: &impl IsA<gtk4::Widget>,
    text: String,
    risk: PasteRisk,
    input: UserInputSender,
) {
    let (heading, reason) = match risk {
        PasteRisk::LineBreak => (
            "Paste text that may run commands?",
            "The text contains a line break, so the program may run it as soon as it arrives.",
        ),
        PasteRisk::BracketedPasteEnd => (
            "Paste text with a bracketed paste terminator?",
            "The text contains the sequence that ends a bracketed paste. Its escape is pasted as \
             a space, so the program does not receive the sequence.",
        ),
    };
    let dialog = libadwaita::AlertDialog::new(Some(heading), Some(reason));
    dialog.add_responses(&[(CANCEL_RESPONSE, "Cancel"), (PASTE_RESPONSE, "Paste")]);
    dialog.set_response_appearance(PASTE_RESPONSE, libadwaita::ResponseAppearance::Destructive);
    dialog.set_default_response(Some(CANCEL_RESPONSE));
    dialog.set_close_response(CANCEL_RESPONSE);
    let preview = gtk4::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .build();
    preview.buffer().set_text(&text);
    // The dialog lies outside the window's overlay layer, which handles text everywhere else.
    overlay_layer::refuse_own_popups(&preview);
    let scrolled = gtk4::ScrolledWindow::builder()
        .child(&preview)
        .propagate_natural_height(true)
        .max_content_height(PASTE_PREVIEW_HEIGHT_MAX)
        .build();
    dialog.set_extra_child(Some(&scrolled));
    dialog.choose(
        Some(widget),
        None::<&gtk4::gio::Cancellable>,
        move |response| {
            if response == PASTE_RESPONSE {
                send(
                    &input,
                    UserInput::Paste {
                        text,
                        confirmed: true,
                    },
                );
            }
        },
    );
}

fn send(input: &UserInputSender, user_input: UserInput) {
    if let Err(error) = input.send(user_input) {
        eprintln!("the paste did not reach the terminal: {error}");
    }
}
