use leptos::prelude::*;
use mimux_models::terminal::TerminalOutputCadence;

use super::stored_bool_preference::use_stored_bool_preference;
use crate::shared::browser_storage::BrowserStorageKey;

const NETWORK_SAVING_PREFERENCE_STORAGE_KEY: BrowserStorageKey<bool> =
    BrowserStorageKey::new("mimux.network.saving");
/// Four frames a second keep a spinner moving while sending far fewer packets than its redraws.
/// Evaluated at compile time, so an interval out of range fails the build.
const NETWORK_SAVING_TERMINAL_OUTPUT_CADENCE: TerminalOutputCadence =
    match TerminalOutputCadence::try_from_interval_ms(250) {
        Ok(cadence) => cadence,
        Err(_) => panic!("the network saving cadence is out of range"),
    };

/// Whether this device asks the server to send fewer, larger packets, as on a metered network.
#[derive(Clone, Copy)]
pub(crate) struct NetworkSavingPreference {
    pub(crate) enabled: Signal<bool>,
    pub(crate) set_enabled: Callback<bool>,
    pub(crate) persistence_failed: RwSignal<bool>,
}

impl NetworkSavingPreference {
    /// The output cadence a terminal stream opening now asks for.
    pub(crate) fn terminal_output_cadence_untracked(self) -> Option<TerminalOutputCadence> {
        terminal_output_cadence(self.enabled.get_untracked())
    }
}

fn terminal_output_cadence(network_saving: bool) -> Option<TerminalOutputCadence> {
    network_saving.then_some(NETWORK_SAVING_TERMINAL_OUTPUT_CADENCE)
}

pub(crate) fn provide_network_saving_preference() {
    let preference = use_stored_bool_preference(&NETWORK_SAVING_PREFERENCE_STORAGE_KEY, false);
    provide_context(NetworkSavingPreference {
        enabled: preference.value,
        set_enabled: preference.set_value,
        persistence_failed: preference.persistence_failed,
    });
}
