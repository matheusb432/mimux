//! Persists theme selection and applies it to the document root.

use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::use_local_storage;
use wasm_bindgen::JsCast;

use super::application_theme_palette;

/// Shared, local-storage-backed theme selection.
#[derive(Clone, Copy)]
pub struct ThemeContext {
    pub name: Signal<String>,
    pub set_name: WriteSignal<String>,
}

/// Applies a built-in theme to `:root`.
fn apply(name: &str) {
    let Some(root) = document().document_element() else {
        return;
    };
    let Ok(el) = root.dyn_into::<web_sys::HtmlElement>() else {
        return;
    };

    let _ = el.set_attribute(
        "data-theme",
        application_theme_palette::resolve_theme_id(name),
    );
}

/// Provides persisted theme state and reapplies it after each change.
pub fn provide_theme() -> ThemeContext {
    let (name, set_name, _) = use_local_storage::<String, FromToStringCodec>("mimux.theme");

    Effect::new(move |_| apply(&name.get()));

    let context = ThemeContext { name, set_name };
    provide_context(context);
    context
}
