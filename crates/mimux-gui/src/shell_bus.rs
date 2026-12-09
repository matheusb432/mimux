//! Mimux Shell's `io.github.mimux.Shell1`, which the GNOME Shell extension serves on GNOME Shell's
//! connection: a probe of whether it runs, and its `Show` call, by which the quake and the Ask
//! window ask the extension to show them; [the extension's
//! guide](../../../docs/agents/gnome-shell.md) owns the contract.

use std::time::Duration;

use gtk4::{gio, glib, prelude::*};

/// GNOME Shell's bus name, on whose connection the extension serves [`SHELL_INTERFACE`].
pub const SHELL_BUS_NAME: &str = "org.gnome.Shell";
pub const SHELL_PATH: &str = "/io/github/mimux/Shell";
pub const SHELL_INTERFACE: &str = "io.github.mimux.Shell1";
/// How long a window waits for the extension to show it before presenting itself.
pub const SHELL_CALL_TIMEOUT: Duration = Duration::from_secs(1);
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";

/// Reads Mimux Shell's properties, which every version of the extension answers, so it succeeds
/// while the extension serves [`SHELL_INTERFACE`]. Fails with the reason when GNOME Shell or the
/// extension is absent, or answers no sooner than [`SHELL_CALL_TIMEOUT`].
pub async fn probe_shell(connection: &gio::DBusConnection) -> Result<(), glib::Error> {
    let timeout_ms = i32::try_from(SHELL_CALL_TIMEOUT.as_millis()).unwrap_or(i32::MAX);
    connection
        .call_future(
            Some(SHELL_BUS_NAME),
            SHELL_PATH,
            PROPERTIES_INTERFACE,
            "GetAll",
            Some(&(SHELL_INTERFACE,).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            timeout_ms,
        )
        .await?;
    Ok(())
}

/// Asks the extension to show and focus the window of `application_id`, for `reason` when the
/// window has one. GNOME raises a window that asks for itself only with an activation token, and
/// the extension needs none. Fails when no extension answers or the one that does refuses, as one
/// that predates showing that window does, so the caller presents the window itself.
pub async fn show_window(
    connection: &gio::DBusConnection,
    application_id: &str,
    reason: Option<&str>,
) -> Result<(), glib::Error> {
    let options = glib::VariantDict::new(None);
    options.insert("application-id", application_id);
    if let Some(reason) = reason {
        options.insert("reason", reason);
    }
    let timeout_ms = i32::try_from(SHELL_CALL_TIMEOUT.as_millis()).unwrap_or(i32::MAX);
    connection
        .call_future(
            Some(SHELL_BUS_NAME),
            SHELL_PATH,
            SHELL_INTERFACE,
            "Show",
            Some(&glib::Variant::tuple_from_iter([options.end()])),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            timeout_ms,
        )
        .await?;
    Ok(())
}
