//! Persists theme selection and applies it to the document root.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::application_theme_palette::ApplicationThemeId;
use crate::shared::browser_storage::BrowserStorageKey;

const APPLICATION_THEME_STORAGE_KEY: BrowserStorageKey<ApplicationThemeId> =
    BrowserStorageKey::new("mimux.theme");

/// Shared, local-storage-backed theme selection.
#[derive(Clone, Copy)]
pub struct ThemeContext {
    pub name: Signal<ApplicationThemeId>,
    pub set_name: WriteSignal<ApplicationThemeId>,
}

/// Applies a built-in theme to `:root`.
fn apply(theme: ApplicationThemeId) {
    let Some(root) = document().document_element() else {
        return;
    };
    let Ok(el) = root.dyn_into::<web_sys::HtmlElement>() else {
        return;
    };

    let _ = el.set_attribute("data-theme", theme.as_str());
}

/// Provides persisted theme state and reapplies it after each change.
pub fn provide_theme() -> ThemeContext {
    let (name, set_name) = APPLICATION_THEME_STORAGE_KEY.use_value();

    // Applied before the first frame as well, so a launch never draws the default theme.
    apply(name.get_untracked());
    Effect::new(move |_| apply(name.get()));

    let context = ThemeContext { name, set_name };
    provide_context(context);
    context
}
