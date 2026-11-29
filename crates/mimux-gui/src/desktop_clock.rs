//! The clock the desktop shows times on.

use gtk4::gio::prelude::SettingsExt as _;

use crate::window_shell::status_card::DesktopClock;

/// The clock GNOME's interface settings choose, where they are installed, else 24 hours.
#[must_use]
pub fn desktop_clock() -> DesktopClock {
    const SCHEMA: &str = "org.gnome.desktop.interface";
    let installed = gtk4::gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(SCHEMA, true))
        .is_some_and(|schema| schema.has_key("clock-format"));
    // Creating settings for a schema that is not installed aborts the process.
    if installed && gtk4::gio::Settings::new(SCHEMA).string("clock-format") == "12h" {
        DesktopClock::TwelveHour
    } else {
        DesktopClock::TwentyFourHour
    }
}
