use leptos::prelude::*;

use super::drag_click_guard::{DragClickGuard, drag_threshold_reached};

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
    #[prop(optional)] on_keyboard_activate: Option<Callback<()>>,
    #[prop(optional)] on_pointer_down: Option<Callback<web_sys::PointerEvent>>,
    #[prop(optional)] on_pointer_release: Option<Callback<web_sys::PointerEvent>>,
    #[prop(optional, into)] aria_pressed: Signal<Option<bool>>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let title = aria_label.clone();
    view! {
        <button
            type="button"
            class=move || format!("group ui-keycap {}", variant.get().as_class())
            data-testid=test_id
            aria-label=aria_label
            title=title
            aria-pressed=move || aria_pressed.get().map(|pressed| pressed.to_string())
            prop:disabled=move || disabled.get()
            tabindex="-1"
            on:click=move |event| {
                if event.detail() == 0 && let Some(on_keyboard_activate) = on_keyboard_activate {
                    on_keyboard_activate.run(());
                } else if let Some(on_click) = on_click {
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
    let scrolling = NodeRef::<leptos::html::Div>::new();
    let start = StoredValue::new(None::<(i32, i32)>);
    let click_guard = DragClickGuard::install(scrolling);
    view! {
        // Preserve the current focus while a key action runs.
        <nav
            data-testid=test_id
            aria-label=aria_label
            class="ui-key-tray"
            on:mousedown=|event| event.prevent_default()
        >
            <div
                node_ref=scrolling
                class="ui-key-tray-scroll"
                on:pointerdown=move |event| {
                    start.set_value(Some((event.client_x(), event.client_y())));
                    click_guard.reset();
                }
                on:pointermove=move |event| {
                    if !click_guard.is_dragged() && let Some((x, y)) = start.get_value()
                        && drag_threshold_reached(event.client_x() - x, event.client_y() - y)
                    {
                        click_guard.mark_dragged();
                    }
                }
                on:pointerup=move |_| start.set_value(None)
                on:pointercancel=move |_| {
                    start.set_value(None);
                    click_guard.mark_dragged();
                }
            >
                <div class="ui-key-tray-content">{children()}</div>
            </div>
        </nav>
    }
}
