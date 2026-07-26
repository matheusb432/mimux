//! Persists theme selection and applies it to the document root.

mod palette;

use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::use_local_storage;
use palette::HexColor;
pub use palette::{BUILTINS, CUSTOM_ID, DEFAULT_ID, next_builtin};
use wasm_bindgen::JsCast;

/// Shared, local-storage-backed theme selection.
#[derive(Clone, Copy)]
pub struct ThemeCtx {
    pub name: Signal<String>,
    pub set_name: WriteSignal<String>,
    pub accent: Signal<String>,
    pub set_accent: WriteSignal<String>,
}

/// Applies a built-in theme and an optional validated custom accent to `:root`.
fn apply(name: &str, accent_raw: &str) {
    let Some(root) = document().document_element() else {
        return;
    };
    let Ok(el) = root.dyn_into::<web_sys::HtmlElement>() else {
        return;
    };

    let _ = el.set_attribute("data-theme", palette::resolve_theme_id(name));

    let custom = (name == CUSTOM_ID)
        .then(|| HexColor::new(accent_raw))
        .flatten();
    match custom {
        Some(hex) => {
            let _ = el.style().set_property("--accent", hex.as_str());
        }
        None => {
            let _ = el.style().remove_property("--accent");
        }
    }
}

/// Provides persisted theme state and reapplies it after each change.
pub fn provide_theme() -> ThemeCtx {
    let (name, set_name, _) = use_local_storage::<String, FromToStringCodec>("sapp.theme");
    let (accent, set_accent, _) =
        use_local_storage::<String, FromToStringCodec>("sapp.theme.accent");

    Effect::new(move |_| apply(&name.get(), &accent.get()));

    let ctx = ThemeCtx {
        name,
        set_name,
        accent,
        set_accent,
    };
    provide_context(ctx);
    ctx
}
