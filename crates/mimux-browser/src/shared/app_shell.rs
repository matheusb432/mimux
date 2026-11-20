//! Asks the service worker that controls the page to cache the application shell the server now
//! serves, with the build assets that shell loads.

use futures_util::future::{Either, select};
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

/// The message [the service worker](../../pwa/sw.js) answers on the port sent with it, with
/// whether it cached the newest shell.
pub(crate) const CACHE_NEWEST_SHELL_MESSAGE: &str = "mimux.cache-newest-shell";

/// Bounds the wait for the shell and its build assets, which a slow cellular link downloads.
const CACHE_NEWEST_SHELL_TIMEOUT_MS: u32 = 120_000;

/// What became of a request to cache the newest shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppShellCache {
    /// The service worker holds the newest shell and its build assets.
    Cached,
    /// No service worker controls the page, so its navigations reach the server.
    NoServiceWorker,
    /// The service worker could not fetch them in time, or did not answer.
    Failed,
}

/// Has the service worker that controls the page cache the newest shell and its build assets.
pub(crate) async fn cache_newest() -> AppShellCache {
    let Some(window) = web_sys::window() else {
        return AppShellCache::Failed;
    };
    let navigator = window.navigator();
    // Insecure contexts, such as a page loaded over plain HTTP on the LAN, have no service worker.
    if !js_sys::Reflect::has(&navigator, &JsValue::from_str("serviceWorker")).unwrap_or(false) {
        return AppShellCache::NoServiceWorker;
    }
    let Some(worker) = navigator.service_worker().controller() else {
        return AppShellCache::NoServiceWorker;
    };
    let Ok(channel) = web_sys::MessageChannel::new() else {
        return AppShellCache::Failed;
    };
    let reply = js_sys::Promise::new(&mut |resolve, _reject| {
        let on_reply = Closure::once_into_js(move |event: web_sys::MessageEvent| {
            let _ = resolve.call1(&JsValue::UNDEFINED, &event.data());
        });
        channel
            .port1()
            .set_onmessage(Some(on_reply.unchecked_ref()));
    });
    let transfer = js_sys::Array::of1(&channel.port2());
    if worker
        .post_message_with_transferable(&JsValue::from_str(CACHE_NEWEST_SHELL_MESSAGE), &transfer)
        .is_err()
    {
        return AppShellCache::Failed;
    }
    let reply = JsFuture::from(reply);
    let timeout = gloo_timers::future::TimeoutFuture::new(CACHE_NEWEST_SHELL_TIMEOUT_MS);
    let cache = match select(reply, timeout).await {
        Either::Left((Ok(cached), _)) if cached.as_bool() == Some(true) => AppShellCache::Cached,
        Either::Left(_) | Either::Right(_) => AppShellCache::Failed,
    };
    channel.port1().close();
    cache
}
