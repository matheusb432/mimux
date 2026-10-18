use leptos::prelude::*;
use mimux_wire::terminal::TerminalBandwidthMode;

use super::stored_bool_preference::use_stored_bool_preference;
use crate::shared::browser_storage::BrowserStorageKey;

const TERMINAL_BANDWIDTH_PREFERENCE_STORAGE_KEY: BrowserStorageKey<bool> =
    BrowserStorageKey::new("mimux.terminal.lowBandwidth");

#[derive(Clone, Copy)]
pub(crate) struct TerminalBandwidthPreference {
    pub(crate) mode: Signal<TerminalBandwidthMode>,
    pub(crate) set_enabled: Callback<bool>,
    pub(crate) persistence_failed: Signal<bool>,
}

pub(crate) fn provide_terminal_bandwidth_preference() {
    let preference = use_stored_bool_preference(&TERMINAL_BANDWIDTH_PREFERENCE_STORAGE_KEY, false);
    let stored = preference.value;
    provide_context(TerminalBandwidthPreference {
        mode: Signal::derive(move || {
            if stored.get() {
                TerminalBandwidthMode::Low
            } else {
                TerminalBandwidthMode::Standard
            }
        }),
        set_enabled: preference.set_value,
        persistence_failed: preference.persistence_failed.into(),
    });
}
