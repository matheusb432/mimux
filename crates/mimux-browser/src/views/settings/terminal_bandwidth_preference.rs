use leptos::prelude::*;
use leptos_use::storage::UseStorageOptions;
use mimux_wire::terminal::TerminalBandwidthMode;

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
    let persistence_failed = RwSignal::new(false);
    let (stored, set_stored) = TERMINAL_BANDWIDTH_PREFERENCE_STORAGE_KEY.use_value_with_options(
        UseStorageOptions::default()
            .initial_value(false)
            .on_error(move |_| persistence_failed.set(true)),
    );
    provide_context(TerminalBandwidthPreference {
        mode: Signal::derive(move || {
            if stored.get() {
                TerminalBandwidthMode::Low
            } else {
                TerminalBandwidthMode::Standard
            }
        }),
        set_enabled: Callback::new(move |enabled| set_stored.set(enabled)),
        persistence_failed: persistence_failed.into(),
    });
}
