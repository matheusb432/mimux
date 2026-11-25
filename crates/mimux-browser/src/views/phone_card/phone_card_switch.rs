//! Home's switch for the phone card, present while the box in use holds its key.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::phone_card::PhoneCardState;

use super::{phone_card_feed::PhoneCardContext, phone_card_request::PhoneCardRequest};
use crate::shared::{
    toast::toast_context::ToastContext,
    ui::{header_icon_button::HeaderIconButton, lucide_icon::LucideIcon},
};

/// Lit while the card shows; a tap turns it on or off.
#[component]
pub(crate) fn PhoneCardSwitch() -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let card = expect_context::<PhoneCardContext>();
    card.follow();
    let shown = card.shown();
    let available = Memo::new(move |_| shown.with(Option::is_some));
    let on = Signal::derive(move || shown.get().is_some_and(PhoneCardState::is_on));
    let on_click = Callback::new(move |()| {
        switch(card, client.clone(), toasts, i18n.get_locale_untracked());
    });
    view! {
        <Show when=move || available.get()>
            <HeaderIconButton
                aria_label=Signal::derive(move || {
                    if on.get() {
                        t_string!(i18n, phone_card.switch_on).to_owned()
                    } else {
                        t_string!(i18n, phone_card.switch_off).to_owned()
                    }
                })
                aria_pressed=on
                aria_busy=card.switching
                on_click
            >
                <LucideIcon icon=icondata::LuSmartphone size=20 />
            </HeaderIconButton>
        </Show>
    }
}

/// Turns the card on or off, unless a request to is unanswered.
fn switch(card: PhoneCardContext, client: MimuxClient, toasts: ToastContext, locale: Locale) {
    let Some(state) = card.shown().get_untracked() else {
        return;
    };
    if card.switching.get_untracked() {
        return;
    }
    card.switching.set(true);
    let request = PhoneCardRequest::from_state(state);
    spawn_local(async move {
        let answer = request.send(&client).await;
        card.switching.try_set(false);
        let known = card.shown().try_get_untracked().flatten();
        if let Some(message) = request.failure_message(locale, &answer, known) {
            toasts.error(message);
        }
    });
}
