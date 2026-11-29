//! The wake relay's link: a page another device serves, such as the home phone's, that wakes
//! the computers while none of them answers. The app keeps the address the computer it uses gave,
//! since it needs it exactly when no computer answers, and opens it as a link because a secure page
//! may open a plain-HTTP page but not fetch from one.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::connections::wake_relay::WakeRelayAddress;
use mimux_ui_contracts::test_ids;

use crate::shared::browser_storage::{BrowserStorageKey, local_storage};

const WAKE_RELAY_STORAGE_KEY: BrowserStorageKey<WakeRelayAddress> =
    BrowserStorageKey::new("mimux.wake_relay.v1");

/// The wake relay this page's app keeps, which a damaged stored value forgets.
pub(crate) fn load_wake_relay() -> Option<WakeRelayAddress> {
    local_storage().and_then(|storage| WAKE_RELAY_STORAGE_KEY.read(&storage).ok().flatten())
}

/// Keeps `relay` for the next launch, or forgets the one kept; a full or refused storage only
/// costs the app the link while no computer has answered since it started.
pub(crate) fn save_wake_relay(relay: Option<&WakeRelayAddress>) {
    let Some(storage) = local_storage() else {
        return;
    };
    let _ = match relay {
        Some(relay) => WAKE_RELAY_STORAGE_KEY.write(&storage, relay),
        None => WAKE_RELAY_STORAGE_KEY.remove(&storage),
    };
}

/// The wake relay the app offers now: while no computer answers and the app keeps an address.
#[derive(Clone, Copy)]
pub(crate) struct WakeRelayOffer(pub(crate) Signal<Option<WakeRelayAddress>>);

/// Links to the wake relay while the app offers it, saying where the link goes.
#[component]
pub(crate) fn WakeRelayLink() -> impl IntoView {
    let i18n = use_i18n();
    let offer = use_context::<WakeRelayOffer>();
    move || {
        let address = offer?.0.get()?;
        let opens = td_string!(
            i18n.get_locale(),
            connections.wake_relay_opens,
            address = address.as_str()
        );
        Some(view! {
            <div class="wake-relay">
                <a
                    class="ui-button"
                    data-variant="secondary"
                    data-size="standard"
                    href=address.to_string()
                    target="_blank"
                    rel="noopener noreferrer"
                    data-testid=test_ids::WAKE_RELAY_LINK.value()
                >
                    {t_string!(i18n, connections.wake_relay)}
                </a>
                <p class="wake-relay-opens">{opens}</p>
            </div>
        })
    }
}
