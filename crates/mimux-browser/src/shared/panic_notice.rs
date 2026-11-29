//! What a panic leaves on screen: a notice that the app stopped, with a link that reloads it. The
//! notice is plain document nodes, since the panic ended the application's own rendering.

use std::cell::Cell;

use mimux_i18n::{Locale, td_string};
use wasm_bindgen::JsCast as _;

use crate::shared::client_events::{
    self,
    panic_message::{PanicMessage, panic_text},
};

thread_local! {
    static NOTICE_LOCALE: Cell<Option<Locale>> = const { Cell::new(None) };
    static NOTICE_SHOWN: Cell<bool> = const { Cell::new(false) };
}

/// Follows the language the app shows, which the notice then speaks.
pub(crate) fn follow_locale(locale: Locale) {
    NOTICE_LOCALE.set(Some(locale));
}

/// Records each panic in the client event log and shows the notice, after the console report.
pub(crate) fn install() {
    std::panic::set_hook(Box::new(|info| {
        console_error_panic_hook::hook(info);
        let message = info
            .payload()
            .downcast_ref::<&'static str>()
            .map(|message| PanicMessage::Fixed(message))
            .or_else(|| {
                info.payload()
                    .downcast_ref::<String>()
                    .map(|message| PanicMessage::Formatted(message))
            });
        let location = info
            .location()
            .map(|location| (location.file(), location.line(), location.column()));
        client_events::record_panic(panic_text(message, location));
        show_notice();
    }));
}

fn show_notice() {
    if NOTICE_SHOWN.replace(true) {
        return;
    }
    let locale = NOTICE_LOCALE.get().unwrap_or_default();
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let _ = draw_notice(&document, locale);
}

fn draw_notice(document: &web_sys::Document, locale: Locale) -> Option<()> {
    let element = |tag: &str, class: &str| {
        let element = document.create_element(tag).ok()?;
        element.set_class_name(class);
        Some(element)
    };
    let notice = element("div", "panic-notice")?;
    notice.set_attribute("role", "alertdialog").ok()?;
    notice.set_attribute("aria-modal", "true").ok()?;
    notice
        .set_attribute("aria-labelledby", "panic-notice-title")
        .ok()?;
    notice
        .set_attribute(
            "data-testid",
            mimux_ui_contracts::test_ids::PANIC_NOTICE.value(),
        )
        .ok()?;
    let card = element("div", "panic-notice-card")?;
    let title = element("h2", "panic-notice-title")?;
    title.set_id("panic-notice-title");
    title.set_text_content(Some(td_string!(locale, application.stopped_title)));
    let description = element("p", "panic-notice-description")?;
    description.set_text_content(Some(td_string!(locale, application.stopped_description)));
    // A link reloads without running the application's code, which the panic left broken; the
    // address leaves out its fragment, whose change alone would not reload.
    let reload = element("a", "ui-button panic-notice-reload")?;
    reload.set_attribute("data-variant", "primary").ok()?;
    reload.set_attribute("data-size", "standard").ok()?;
    let location = web_sys::window()?.location();
    let address = format!(
        "{}{}",
        location.pathname().ok()?,
        location.search().unwrap_or_default()
    );
    reload.set_attribute("href", &address).ok()?;
    // The router leaves external links to the browser, which loads the page anew.
    reload.set_attribute("rel", "external").ok()?;
    reload.set_text_content(Some(td_string!(locale, application.stopped_reload)));
    card.append_child(&title).ok()?;
    card.append_child(&description).ok()?;
    card.append_child(&reload).ok()?;
    notice.append_child(&card).ok()?;
    document.body()?.append_child(&notice).ok()?;
    if let Ok(reload) = reload.dyn_into::<web_sys::HtmlElement>() {
        let _ = reload.focus();
    }
    Some(())
}
