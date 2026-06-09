//! Theme = a handful of CSS-var tokens. Ports `web/themes.js`'s 4 built-ins to
//! Rust; persists the active theme name via `use_local_storage`; applies the core
//! tokens to `:root`. The custom-theme creator is R6 — R2 covers the carry-forward
//! (built-ins + persistence) at skeleton level.

use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::use_local_storage;
use wasm_bindgen::JsCast;

/// (bg, surface, accent, status) — the four swappable core tokens. The richer
/// mockup tokens (diff/terminal colors) stay at their clay defaults in style.css.
pub fn tokens_for(name: &str) -> [(&'static str, &'static str); 4] {
    let (bg, surface, accent, status) = match name {
        "paper" => ("#f4f1ea", "#fffdf7", "#9a6a3a", "#3a7d44"),
        "slate" => ("#1b1e24", "#252a32", "#8aa0c9", "#86c98a"),
        "nocturne" => ("#1a1320", "#241a2c", "#c98ab4", "#9cc97f"),
        _ /* clay */ => ("#1a1713", "#221e19", "#e6a15c", "#8fbf9e"),
    };
    [("--bg", bg), ("--surface", surface), ("--accent", accent), ("--ok", status)]
}

/// Apply a theme's core tokens to the document root.
fn apply(name: &str) {
    if let Some(root) = document().document_element() {
        if let Ok(el) = root.dyn_into::<web_sys::HtmlElement>() {
            let style = el.style();
            for (k, v) in tokens_for(name) {
                let _ = style.set_property(k, v);
            }
        }
    }
}

/// Provide the persisted theme as context and apply it whenever it changes.
/// Returns the (read, write) signals so an AppBar control can cycle it.
pub fn provide_theme() -> (Signal<String>, WriteSignal<String>) {
    let (theme, set_theme, _) =
        use_local_storage::<String, FromToStringCodec>("sapp.theme");
    // Empty string (first run) -> clay.
    Effect::new(move |_| {
        let name = theme.get();
        apply(if name.is_empty() { "clay" } else { &name });
    });
    (theme, set_theme)
}
