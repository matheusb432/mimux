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

/// Renders terminal-key presentation while leaving PTY and pointer-repeat behavior with its caller.
#[component]
pub fn Keycap(
    children: Children,
    #[prop(optional, into)] variant: Signal<KeycapVariant>,
    #[prop(optional)] on_click: Option<Callback<()>>,
    #[prop(optional)] on_pointer_down: Option<Callback<web_sys::PointerEvent>>,
    #[prop(optional)] on_pointer_release: Option<Callback<web_sys::PointerEvent>>,
    #[prop(optional, into)] aria_pressed: Option<Signal<bool>>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="grid h-11 min-w-[42px] flex-none touch-manipulation place-items-center rounded-lg border border-line bg-bg px-2.5 text-[13px] font-semibold [font:inherit] text-text cursor-pointer motion-safe:transition-transform active:scale-95 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            class:border-accent=move || variant.get() == KeycapVariant::Active
            class:text-accent=move || variant.get() == KeycapVariant::Active
            class:shadow-keycap=move || variant.get() == KeycapVariant::Active
            class=("border-danger/40", move || variant.get() == KeycapVariant::Danger)
            class:text-danger=move || variant.get() == KeycapVariant::Danger
            data-testid=test_id
            aria-pressed=move || aria_pressed.map(|pressed| pressed.get().to_string())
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
            {children()}
        </button>
    }
}
