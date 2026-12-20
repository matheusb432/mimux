//! Connections opens the same computer list as the app bar.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::lucide_icon::LucideIcon,
    views::home_phone::{HOME_PHONE_PATH, home_phone_view::use_open_home_phone},
};

/// Opens the computer list from Connections.
#[component]
pub(crate) fn HomePhoneLink(#[prop(into)] shown: Signal<bool>) -> impl IntoView {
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
                            open();
                        }
                    >
                        <span>{t_string!(i18n, connections.computers)}</span>
                        <LucideIcon icon=icondata::LuArrowRight size=18 />
                    </a>
                </div>
            }
        })
    }
}
