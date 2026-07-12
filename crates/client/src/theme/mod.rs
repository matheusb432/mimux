//! Reactive theme facade: persists the active theme id and the custom accent,
//! and applies the resolved theme to `:root` as a `data-theme` attribute plus
//! one inline custom accent, whenever either changes. The pure id-registry
//! lives in [`palette`].

mod palette;

use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::use_local_storage;
use palette::HexColor;
pub use palette::{BUILTINS, CUSTOM_ID, DEFAULT_ID, next_builtin};
use wasm_bindgen::JsCast;

/// Theme state shared down the tree via context: the active id and the custom
/// accent, each a persisted `localStorage`-backed (read, write) signal pair.
#[derive(Clone, Copy)]
pub struct ThemeCtx {
    pub name: Signal<String>,
    pub set_name: WriteSignal<String>,
    pub accent: Signal<String>,
    pub set_accent: WriteSignal<String>,
}

/// Apply the theme: set the `data-theme` attribute on :root (built-ins recolor via
/// CSS), and for the custom theme layer one validated inline `--accent` over the
/// slate base. A malformed/absent custom accent clears the override, so the ramp
/// accent shows through.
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

/// Persist + apply the theme and provide [`ThemeCtx`] to descendants. The
/// `Effect` re-applies whenever the active id or the custom accent changes.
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
