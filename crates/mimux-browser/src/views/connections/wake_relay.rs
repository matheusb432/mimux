//! The way into the home phone screen from the connection status and Connections. The home
//! phone's wake relay wakes the computers while none of them answers, and the app keeps the relay
//! the computer it uses named, so the screen works exactly when no computer answers.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::lucide_icon::LucideIcon,
    views::home_phone::{HOME_PHONE_PATH, home_phone_view::use_open_home_phone},
};

/// Whether the status details offer the home phone now: while no computer answers and the app
/// keeps a relay.
#[derive(Clone, Copy)]
pub(crate) struct WakeRelayOffer(pub(crate) Signal<bool>);

/// Opens the home phone screen while `shown`, running `on_follow` first, as a dialog that closes.
#[component]
pub(crate) fn HomePhoneLink(
    #[prop(into)] shown: Signal<bool>,
    #[prop(optional)] on_follow: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let open = use_open_home_phone();
    move || {
        let open = open.clone();
        shown.get().then(|| {
            view! {
                <div class="wake-relay">
                    <a
                        class="ui-button"
                        data-variant="secondary"
                        data-size="standard"
                        href=HOME_PHONE_PATH
                        data-testid=test_ids::HOME_PHONE_LINK.value()
                        on:click=move |event| {
                            event.prevent_default();
                            if let Some(on_follow) = on_follow {
                                on_follow.run(());
                            }
                            open();
                        }
                    >
                        <LucideIcon icon=icondata::LuSmartphone size=18 />
                        <span>{t_string!(i18n, connections.wake_relay)}</span>
                    </a>
                </div>
            }
        })
    }
}
