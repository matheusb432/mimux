use leptos::prelude::*;

/// Selects the semantic tone of a [`Keycap`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum KeycapVariant {
    /// Presents a standard terminal key.
    #[default]
    Default,
    /// Highlights an armed sticky modifier.
    Active,
    /// Highlights an interrupt or destructive terminal key.
    Danger,
}

/// Renders compact terminal-key presentation while leaving PTY behavior with its caller.
#[component]
pub fn Keycap(
    children: Children,
    #[prop(optional, into)] variant: Signal<KeycapVariant>,
    #[prop(optional)] on_click: Option<Callback<()>>,
    #[prop(optional)] on_pointer_down: Option<Callback<web_sys::PointerEvent>>,
    #[prop(optional)] on_pointer_release: Option<Callback<web_sys::PointerEvent>>,
    #[prop(optional, into)] aria_pressed: Signal<Option<bool>>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="group grid h-7 min-w-10 flex-none touch-manipulation place-items-center border-0 bg-transparent p-0 text-micro font-semibold cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-45"
            class:text-text=move || variant.get() != KeycapVariant::Danger
            class:text-danger=move || variant.get() == KeycapVariant::Danger
            data-testid=test_id
            aria-label=aria_label
            aria-pressed=move || aria_pressed.get().map(|pressed| pressed.to_string())
            prop:disabled=move || disabled.get()
            tabindex="-1"
            on:click=move |_| {
                if let Some(on_click) = on_click {
                    on_click.run(());
                }
            }
            on:pointerdown=move |event| {
                if let Some(on_pointer_down) = on_pointer_down {
                    on_pointer_down.run(event);
                }
            }
            on:pointerup=move |event| {
                if let Some(on_pointer_release) = on_pointer_release {
                    on_pointer_release.run(event);
                }
            }
            on:pointercancel=move |event| {
                if let Some(on_pointer_release) = on_pointer_release {
                    on_pointer_release.run(event);
                }
            }
            on:pointerleave=move |event| {
                if let Some(on_pointer_release) = on_pointer_release {
                    on_pointer_release.run(event);
                }
            }
        >
            <span
                class="grid h-full w-full place-items-center border-r border-line bg-transparent px-1.5 duration-150 group-active:bg-surface2 group-active:text-accent motion-safe:transition-colors motion-safe:group-active:animate-keycap-feedback"
                class:bg-surface2=move || variant.get() == KeycapVariant::Active
                class:text-accent=move || variant.get() == KeycapVariant::Active
                class=(
                    "motion-safe:animate-keycap-feedback",
                    move || { variant.get() == KeycapVariant::Active },
                )
            >
                {children()}
            </span>
        </button>
    }
}

/// Renders a dense, horizontally scrollable tray of [`Keycap`] controls.
#[component]
pub fn KeyTray(
    children: Children,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        // Preserve the current focus while a key action runs.
        <nav
            data-testid=test_id
            aria-label=aria_label
            class="flex h-compact-action-bar flex-none items-center overflow-hidden border-t border-line bg-surface"
            on:mousedown=|event| event.prevent_default()
        >
            <div class="flex min-w-0 flex-1 overflow-x-auto overscroll-contain">{children()}</div>
        </nav>
    }
}
