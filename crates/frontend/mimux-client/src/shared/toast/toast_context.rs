//! Application-wide toast state, timers, and presentation.

use std::time::Duration;

use leptos::{leptos_dom::helpers::set_timeout, prelude::*};

use super::toast_queue::{self, Toast, ToastLevel};

/// How long a toast stays before it auto-dismisses.
const AUTO_DISMISS: Duration = Duration::from_secs(4);

/// Copyable handle to the application toast queue.
#[derive(Clone, Copy)]
pub struct ToastContext {
    items: RwSignal<Vec<Toast>>,
    next_id: RwSignal<u64>,
}

impl ToastContext {
    pub fn success(&self, message: impl Into<String>) {
        self.raise(ToastLevel::Success, message.into());
    }
    pub fn error(&self, message: impl Into<String>) {
        self.raise(ToastLevel::Error, message.into());
    }
    pub fn warning(&self, message: impl Into<String>) {
        self.raise(ToastLevel::Warning, message.into());
    }

    /// Removes a toast before its timer expires.
    pub fn dismiss(&self, id: u64) {
        self.items.update(|list| toast_queue::dismiss(list, id));
    }

    fn raise(&self, level: ToastLevel, message: String) {
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        self.items
            .update(|list| toast_queue::push(list, id, level, message));

        let items = self.items;
        set_timeout(
            move || items.update(|list| toast_queue::dismiss(list, id)),
            AUTO_DISMISS,
        );
    }
}

/// Creates and provides the toast queue. Call once at the application root.
pub fn provide_toasts() -> ToastContext {
    let context = ToastContext {
        items: RwSignal::new(Vec::new()),
        next_id: RwSignal::new(0),
    };
    provide_context(context);
    context
}

/// Renders the fixed stack of active toasts.
#[component]
pub fn ToastLayer() -> impl IntoView {
    let toast_context = expect_context::<ToastContext>();

    view! {
        <div
            class="fixed top-0 left-0 right-0 z-(--z-toast) flex flex-col gap-2
            pt-toast-safe-area-top px-3 pointer-events-none"
            role="status"
            aria-live="polite"
        >
            <For each=move || toast_context.items.get() key=|toast| toast.id let:toast>
                {
                    let id = toast.id;
                    let level = toast.level;
                    view! {
                        <button
                            class="pointer-events-auto w-full cursor-pointer rounded-xl border
                            border-l-4 border-line bg-surface2 px-3 py-2.5 text-left text-text
                            shadow-toast motion-safe:animate-toast-in focus:outline-none
                            focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
                            class=("border-l-accent", level == ToastLevel::Success)
                            class=("border-l-danger", level == ToastLevel::Error)
                            class=("border-l-warning", level == ToastLevel::Warning)
                            on:click=move |_| toast_context.dismiss(id)
                        >
                            {toast.message.clone()}
                        </button>
                    }
                }
            </For>
        </div>
    }
}
