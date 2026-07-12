//! App-wide toast notifications: a `Copy` [`ToastsCtx`] handle any component
//! pulls from context to raise success/error/warning/info messages, and the
//! single [`ToastLayer`] overlay that renders them. Pure list logic lives in
//! `core`; this shell owns ids, the auto-dismiss timers, and the DOM.

mod core;

pub use core::{Toast, ToastLevel};
use std::time::Duration;

use leptos::{leptos_dom::helpers::set_timeout, prelude::*};

/// How long a toast stays before it auto-dismisses.
const AUTO_DISMISS: Duration = Duration::from_secs(4);

/// Handle to the toast queue, provided at app root. Cheap to copy into any
/// event handler or async callback.
#[derive(Clone, Copy)]
pub struct ToastsCtx {
    items: RwSignal<Vec<Toast>>,
    next_id: RwSignal<u64>,
}

impl ToastsCtx {
    pub fn success(&self, message: impl Into<String>) {
        self.raise(ToastLevel::Success, message.into());
    }
    pub fn error(&self, message: impl Into<String>) {
        self.raise(ToastLevel::Error, message.into());
    }
    pub fn warning(&self, message: impl Into<String>) {
        self.raise(ToastLevel::Warning, message.into());
    }
    #[allow(dead_code)] // reserved: the toast API deliberately provides all four levels
    pub fn info(&self, message: impl Into<String>) {
        self.raise(ToastLevel::Info, message.into());
    }

    /// Removes a toast early (tap-to-dismiss).
    pub fn dismiss(&self, id: u64) {
        self.items.update(|list| core::dismiss(list, id));
    }

    fn raise(&self, level: ToastLevel, message: String) {
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        self.items
            .update(|list| core::push(list, id, level, message));

        let items = self.items;
        set_timeout(
            move || items.update(|list| core::dismiss(list, id)),
            AUTO_DISMISS,
        );
    }
}

/// Creates the queue and provides it in context. Call once, at app root,
/// before any consumer (e.g. `provide_tab_profiles`).
pub fn provide_toasts() -> ToastsCtx {
    let ctx = ToastsCtx {
        items: RwSignal::new(Vec::new()),
        next_id: RwSignal::new(0),
    };
    provide_context(ctx);
    ctx
}

/// The fixed overlay stack that renders the live toasts. Mount once inside the
/// app root.
#[component]
pub fn ToastLayer() -> impl IntoView {
    let ctx = use_context::<ToastsCtx>().expect("ToastsCtx");

    view! {
        <div
            class="fixed top-0 left-0 right-0 z-[1000] flex flex-col gap-2
            pt-[calc(env(safe-area-inset-top,0px)+10px)] px-3 pointer-events-none"
            role="status"
            aria-live="polite"
        >
            <For each=move || ctx.items.get() key=|t| t.id let:toast>
                {
                    let id = toast.id;
                    view! {
                        <button class=toast_class(toast.level) on:click=move |_| ctx.dismiss(id)>
                            {toast.message.clone()}
                        </button>
                    }
                }
            </For>
        </div>
    }
}

/// Full literal utility string per level — the level only ever changes the
/// left-border accent color, but the whole class must stay literal so
/// Tailwind's scanner can see it (no runtime string concatenation).
fn toast_class(level: ToastLevel) -> &'static str {
    match level {
        ToastLevel::Success => {
            "pointer-events-auto w-full text-left [font:inherit] text-text bg-surface2 \
             border border-line border-l-4 border-l-accent rounded-[10px] py-2.5 px-3 \
             shadow-[0_6px_18px_rgba(0,0,0,0.35)] cursor-pointer animate-[toast-in_160ms_ease-out]"
        }
        ToastLevel::Error => {
            "pointer-events-auto w-full text-left [font:inherit] text-text bg-surface2 \
             border border-line border-l-4 border-l-danger rounded-[10px] py-2.5 px-3 \
             shadow-[0_6px_18px_rgba(0,0,0,0.35)] cursor-pointer animate-[toast-in_160ms_ease-out]"
        }
        ToastLevel::Warning => {
            "pointer-events-auto w-full text-left [font:inherit] text-text bg-surface2 \
             border border-line border-l-4 border-l-amber rounded-[10px] py-2.5 px-3 \
             shadow-[0_6px_18px_rgba(0,0,0,0.35)] cursor-pointer animate-[toast-in_160ms_ease-out]"
        }
        ToastLevel::Info => {
            "pointer-events-auto w-full text-left [font:inherit] text-text bg-surface2 \
             border border-line border-l-4 border-l-accent2 rounded-[10px] py-2.5 px-3 \
             shadow-[0_6px_18px_rgba(0,0,0,0.35)] cursor-pointer animate-[toast-in_160ms_ease-out]"
        }
    }
}
