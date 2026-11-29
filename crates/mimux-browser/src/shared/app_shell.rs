//! Asks the service worker that controls the page to cache the application shell a box of the
//! workspace now serves, with the build assets that shell loads, under the page's own address, and
//! for the times it started the page from its held shell.

use futures_util::future::{Either, select};
use mimux_models::connections::{
    ConnectionOrigin,
    client_event::{ClientEventTime, ServiceWorkerFallbackCause},
};
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

/// The type of the message [the service worker](../../pwa/sw.js) answers on the port sent with
/// it, with whether it holds a shell at least as new as the named box's.
pub(crate) const CACHE_NEWEST_SHELL_MESSAGE: &str = "mimux.cache-newest-shell";

/// The type of the message [the service worker](../../pwa/sw.js) answers on the port sent with
/// it, with the fallbacks to its held shell it took since it was last asked: `{ at, cause }`
/// objects, `at` in Unix milliseconds.
pub(crate) const TAKE_SHELL_FALLBACKS_MESSAGE: &str = "mimux.take-shell-fallbacks";

/// Bounds the wait for the shell and its build assets, which a slow cellular link downloads.
const CACHE_NEWEST_SHELL_TIMEOUT_MS: u32 = 120_000;
/// Bounds the wait for the fallbacks, which the worker reads from its own storage.
const TAKE_SHELL_FALLBACKS_TIMEOUT_MS: u32 = 5_000;

/// What became of a request to cache the newest shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppShellCache {
    /// The service worker holds the box's shell and its build assets, or a newer build.
    Cached,
    /// No service worker controls the page, so its navigations reach the server.
    NoServiceWorker,
    /// The service worker could not fetch them in time, or did not answer.
    Failed,
}

/// The fallbacks to its held shell that the service worker took since it was last asked, as the
/// client event log records them; none without a service worker or its answer in time.
pub(crate) async fn take_shell_fallbacks() -> Vec<(ClientEventTime, ServiceWorkerFallbackCause)> {
    let Some(worker) = controlling_worker() else {
        return Vec::new();
    };
    let Ok(channel) = web_sys::MessageChannel::new() else {
        return Vec::new();
    };
    let reply = reply_on(&channel);
    let transfer = js_sys::Array::of1(&channel.port2());
    if worker
        .post_message_with_transferable(&JsValue::from_str(TAKE_SHELL_FALLBACKS_MESSAGE), &transfer)
        .is_err()
    {
        return Vec::new();
    }
    let timeout = gloo_timers::future::TimeoutFuture::new(TAKE_SHELL_FALLBACKS_TIMEOUT_MS);
    let fallbacks = match select(JsFuture::from(reply), timeout).await {
        Either::Left((Ok(fallbacks), _)) => js_sys::Array::from(&fallbacks)
            .iter()
            .filter_map(|fallback| {
                let at = js_sys::Reflect::get(&fallback, &JsValue::from_str("at"))
                    .ok()?
                    .as_f64()
                    .and_then(|at| num_traits::ToPrimitive::to_i64(&at))?;
                let cause = js_sys::Reflect::get(&fallback, &JsValue::from_str("cause"))
                    .ok()?
                    .as_string()?;
                Some((
                    ClientEventTime::from_unix_millis(at),
                    ServiceWorkerFallbackCause::from_name(&cause)?,
                ))
            })
            .collect(),
        Either::Left(_) | Either::Right(_) => Vec::new(),
    };
    channel.port1().close();
    fallbacks
}

/// The service worker that controls the page; insecure contexts, such as a page loaded over plain
/// HTTP on the LAN, have none.
fn controlling_worker() -> Option<web_sys::ServiceWorker> {
    let navigator = web_sys::window()?.navigator();
    if !js_sys::Reflect::has(&navigator, &JsValue::from_str("serviceWorker")).unwrap_or(false) {
        return None;
    }
    navigator.service_worker().controller()
}

/// Resolves with the data of the first message that arrives on `channel`'s first port.
fn reply_on(channel: &web_sys::MessageChannel) -> js_sys::Promise {
    js_sys::Promise::new(&mut |resolve, _reject| {
        let on_reply = Closure::once_into_js(move |event: web_sys::MessageEvent| {
            let _ = resolve.call1(&JsValue::UNDEFINED, &event.data());
        });
        channel
            .port1()
            .set_onmessage(Some(on_reply.unchecked_ref()));
    })
}

/// Has the service worker that controls the page cache the shell the box at `source` serves and
/// its build assets.
pub(crate) async fn cache_newest(source: &ConnectionOrigin) -> AppShellCache {
    let Some(worker) = controlling_worker() else {
        return AppShellCache::NoServiceWorker;
    };
    let Ok(channel) = web_sys::MessageChannel::new() else {
        return AppShellCache::Failed;
    };
    let reply = reply_on(&channel);
    let message = js_sys::Object::new();
    for (key, value) in [
        ("type", CACHE_NEWEST_SHELL_MESSAGE),
        ("origin", source.as_str()),
    ] {
        if js_sys::Reflect::set(&message, &JsValue::from_str(key), &JsValue::from_str(value))
            .is_err()
        {
            return AppShellCache::Failed;
        }
    }
    let transfer = js_sys::Array::of1(&channel.port2());
    if worker
        .post_message_with_transferable(&message, &transfer)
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
