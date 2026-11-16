//! Writes text to the desktop's clipboard or primary selection.
//!
//! Mutter, GNOME's Wayland compositor, takes a client's write only while the client has keyboard
//! focus, and only when the client's latest key or button press is newer than the current
//! selection's; it drops any other write without telling the client. A program's copy (OSC 52)
//! arrives without input, a hidden quake has no focus, and another application's copy outranks
//! every press before it, so such writes would vanish. Mimux Shell's `Copy` writes as GNOME Shell
//! itself, which neither rule limits: a write goes there first, and through GTK when no extension
//! takes it, as on other desktops or before GNOME Shell loads an extension that has `Copy`.

use std::{cell::Cell, time::Duration};

use gtk4::{gdk, gio, glib, prelude::*};
use mimux_gui::shell_bus::{SHELL_BUS_NAME, SHELL_INTERFACE, SHELL_PATH};
use mimux_terminal_engine::ClipboardDestination;

/// How long a write waits for Mimux Shell before writing through GTK instead.
const SHELL_COPY_TIMEOUT: Duration = Duration::from_secs(1);

/// The selections a write replaces, named as Mimux Shell's `Copy` names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DesktopSelection {
    Clipboard,
    Primary,
}

impl DesktopSelection {
    /// The selection a program's request names; X11's `s` names the primary selection too.
    pub(crate) fn from_destination(destination: ClipboardDestination) -> Self {
        match destination {
            ClipboardDestination::Standard => Self::Clipboard,
            ClipboardDestination::Primary | ClipboardDestination::Selection => Self::Primary,
        }
    }

    pub(crate) fn gtk_clipboard(self, widget: &impl IsA<gtk4::Widget>) -> gdk::Clipboard {
        match self {
            Self::Clipboard => widget.clipboard(),
            Self::Primary => widget.primary_clipboard(),
        }
    }

    fn shell_name(self) -> &'static str {
        match self {
            Self::Clipboard => "clipboard",
            Self::Primary => "primary",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Clipboard => 0,
            Self::Primary => 1,
        }
    }
}

/// Replaces `selection`'s text on `widget`'s display with `text`.
pub(crate) fn write_text(
    widget: &impl IsA<gtk4::Widget>,
    selection: DesktopSelection,
    text: String,
) {
    let clipboard = selection.gtk_clipboard(widget);
    let write = WriteOrder::next(selection);
    glib::spawn_future_local(async move {
        let outcome = copy_through_shell(selection, &text).await;
        report_shell_outcome(outcome.as_ref().err());
        // A later write may have reached the shell while this one waited; it stays.
        if outcome.is_err() && write.is_latest() {
            clipboard.set_text(&text);
        }
    });
}

async fn copy_through_shell(selection: DesktopSelection, text: &str) -> Result<(), glib::Error> {
    let connection = gio::bus_get_future(gio::BusType::Session).await?;
    let options = glib::VariantDict::new(None);
    options.insert("text", text);
    options.insert("selection", selection.shell_name());
    let timeout_ms = i32::try_from(SHELL_COPY_TIMEOUT.as_millis()).unwrap_or(i32::MAX);
    connection
        .call_future(
            Some(SHELL_BUS_NAME),
            SHELL_PATH,
            SHELL_INTERFACE,
            "Copy",
            Some(&glib::Variant::tuple_from_iter([options.end()])),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            timeout_ms,
        )
        .await?;
    Ok(())
}

thread_local! {
    /// The latest write to each selection, by [`DesktopSelection::index`].
    static LATEST_WRITES: Cell<[u64; 2]> = const { Cell::new([0; 2]) };
    /// Whether the shell took the latest write, so a change of route is logged once.
    static SHELL_TOOK_LATEST: Cell<Option<bool>> = const { Cell::new(None) };
}

/// A write's place among the writes to its selection on this thread, GTK's.
#[derive(Debug)]
struct WriteOrder {
    selection: DesktopSelection,
    sequence: u64,
}

impl WriteOrder {
    fn next(selection: DesktopSelection) -> Self {
        let sequence = LATEST_WRITES.with(|latest| {
            let mut writes = latest.get();
            writes[selection.index()] += 1;
            latest.set(writes);
            writes[selection.index()]
        });
        Self {
            selection,
            sequence,
        }
    }

    fn is_latest(&self) -> bool {
        LATEST_WRITES.with(|latest| latest.get()[self.selection.index()] == self.sequence)
    }
}

fn report_shell_outcome(error: Option<&glib::Error>) {
    let took = error.is_none();
    if SHELL_TOOK_LATEST.with(|latest| latest.replace(Some(took))) == Some(took) {
        return;
    }
    match error {
        None => tracing::info!("copying through Mimux Shell"),
        Some(error) => {
            tracing::info!(%error, "copying through GTK, since Mimux Shell did not take the copy");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_write_to_a_selection_supersedes_an_earlier_one() {
        let first = WriteOrder::next(DesktopSelection::Clipboard);
        let primary = WriteOrder::next(DesktopSelection::Primary);
        assert!(first.is_latest());

        let second = WriteOrder::next(DesktopSelection::Clipboard);

        assert!(!first.is_latest());
        assert!(second.is_latest());
        assert!(primary.is_latest());
    }

    #[test]
    fn programs_name_the_primary_selection_two_ways() {
        let selections = [
            ClipboardDestination::Standard,
            ClipboardDestination::Primary,
            ClipboardDestination::Selection,
        ]
        .map(DesktopSelection::from_destination);

        assert_eq!(
            selections,
            [
                DesktopSelection::Clipboard,
                DesktopSelection::Primary,
                DesktopSelection::Primary
            ]
        );
    }
}
