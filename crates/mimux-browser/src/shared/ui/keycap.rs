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

impl KeycapVariant {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::Default | Self::Active => "text-text",
            Self::Danger => "text-danger",
        }
    }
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
            class=move || format!("group ui-keycap {}", variant.get().as_class())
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
                class="ui-keycap-surface"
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
            class="ui-key-tray"
            on:mousedown=|event| event.prevent_default()
        >
            <div class="ui-key-tray-scroll">{children()}</div>
        </nav>
    }
}
