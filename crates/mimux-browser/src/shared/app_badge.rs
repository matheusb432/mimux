//! The installed app's icon badge, which browsers without the Badging API leave unchanged.

use std::num::NonZeroUsize;

use wasm_bindgen::{JsCast, JsValue};

/// What the app's icon shows beside it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AppBadge {
    Cleared,
    Count(NonZeroUsize),
}

impl AppBadge {
    pub(crate) fn from_count(count: usize) -> Self {
        NonZeroUsize::new(count).map_or(Self::Cleared, Self::Count)
    }
}

/// Shows `badge` on the app's icon; iOS shows it only once notifications are allowed.
pub(crate) fn show_app_badge(badge: AppBadge) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let navigator = window.navigator();
    let (method_name, arguments) = match badge {
        AppBadge::Cleared => ("clearAppBadge", js_sys::Array::new()),
        AppBadge::Count(count) => (
            "setAppBadge",
            js_sys::Array::of1(&JsValue::from(
                u32::try_from(count.get()).unwrap_or(u32::MAX),
            )),
        ),
    };
    let Ok(method) = js_sys::Reflect::get(&navigator, &JsValue::from_str(method_name)) else {
        return;
    };
    let Some(method) = method.dyn_ref::<js_sys::Function>() else {
        return;
    };
    let Ok(pending) = method.apply(&navigator, &arguments) else {
        return;
    };
    let Ok(pending) = pending.dyn_into::<js_sys::Promise>() else {
        return;
    };
    // A browser without permission rejects; awaiting keeps that out of the console.
    leptos::task::spawn_local(async move {
        let _ = wasm_bindgen_futures::JsFuture::from(pending).await;
    });
}
