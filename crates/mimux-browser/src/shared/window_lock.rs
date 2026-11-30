//! Locks the app's windows of one browser share. The browser releases a window's locks when the
//! window closes or dies.

use std::{cell::RefCell, rc::Rc};

use futures_channel::oneshot;
use futures_util::{FutureExt as _, future::Shared};
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};

/// Keep unstable Web Locks bindings local, as the streaming bindings are.
mod bindings {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        pub type LockManager;
        #[wasm_bindgen(method, catch)]
        pub fn request(
            this: &LockManager,
            name: &str,
            options: &js_sys::Object,
            callback: &js_sys::Function,
        ) -> Result<js_sys::Promise, JsValue>;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WindowLockMode {
    /// Held by any number of windows while none holds it exclusively.
    Shared,
    /// Held by one window.
    Exclusive,
}

impl WindowLockMode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Exclusive => "exclusive",
        }
    }
}

/// A lock this window asked for, and holds once it was granted, until it is dropped.
pub(crate) struct WindowLock {
    granted: Shared<oneshot::Receiver<()>>,
    request: Rc<LockRequest>,
}

struct LockRequest {
    state: RefCell<LockState>,
    /// Withdraws a request the browser has not granted.
    withdrawal: Option<web_sys::AbortController>,
}

enum LockState {
    Requested,
    Held { release: js_sys::Function },
    Released,
}

impl WindowLock {
    pub(crate) fn request(name: &'static str, mode: WindowLockMode) -> Self {
        let (grant, granted) = oneshot::channel();
        let request = Rc::new(LockRequest {
            state: RefCell::new(LockState::Requested),
            withdrawal: web_sys::AbortController::new().ok(),
        });
        if let Some((locks, options)) = locks_and_options(mode, &request) {
            let callback = grant_callback(Rc::clone(&request), grant);
            if let Ok(released) = locks.request(name, &options, callback.as_ref().unchecked_ref()) {
                spawn_local(keep_callback(callback, released));
            }
        }
        Self {
            granted: granted.shared(),
            request,
        }
    }

    /// Resolves once this window holds the lock, or once the browser grants none, as one without
    /// locks and one that refuses them do.
    pub(crate) async fn settled(&self) {
        let _ = self.granted.clone().await;
    }
}

impl Drop for WindowLock {
    fn drop(&mut self) {
        match self.request.state.replace(LockState::Released) {
            LockState::Held { release } => {
                let _ = release.call0(&JsValue::UNDEFINED);
            }
            LockState::Requested => {
                if let Some(withdrawal) = &self.request.withdrawal {
                    withdrawal.abort();
                }
            }
            LockState::Released => {}
        }
    }
}

/// Keeps the callback until `released` settles, up to when the browser may call it; it settles with
/// an error when the browser grants no lock.
async fn keep_callback(callback: GrantCallback, released: js_sys::Promise) {
    let _ = JsFuture::from(released).await;
    drop(callback);
}

type GrantCallback = Closure<dyn FnMut() -> js_sys::Promise>;

/// Returns the promise whose settling releases the lock.
fn grant_callback(request: Rc<LockRequest>, grant: oneshot::Sender<()>) -> GrantCallback {
    Closure::once(move || {
        if matches!(*request.state.borrow(), LockState::Released) {
            return js_sys::Promise::resolve(&JsValue::UNDEFINED);
        }
        let held = js_sys::Promise::new(&mut |release, _| {
            request.state.replace(LockState::Held { release });
        });
        let _ = grant.send(());
        held
    })
}

/// Absent in a browser without locks, as outside a secure context.
fn locks_and_options(
    mode: WindowLockMode,
    request: &LockRequest,
) -> Option<(bindings::LockManager, js_sys::Object)> {
    let navigator = web_sys::window()?.navigator();
    let locks = js_sys::Reflect::get(&navigator, &"locks".into()).ok()?;
    if !locks.is_object() {
        return None;
    }
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"mode".into(), &mode.as_str().into()).ok()?;
    if let Some(withdrawal) = &request.withdrawal {
        js_sys::Reflect::set(&options, &"signal".into(), &withdrawal.signal()).ok()?;
    }
    Some((locks.unchecked_into(), options))
}
