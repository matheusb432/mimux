use leptos::prelude::*;

/// Selects the semantic tone of an [`IconButton`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonTone {
    /// Uses the standard text and surface colors.
    #[default]
    Neutral,
    /// Uses the application accent for navigation or selection actions.
    Accent,
    /// Uses the danger color for destructive actions.
    Danger,
}

/// Selects the outline shape of an [`IconButton`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonShape {
    /// Uses the standard rounded-square control shape.
    #[default]
    Rounded,
    /// Uses a circular control shape.
    Circle,
}

/// Renders an icon-only action with shared tone, shape, state, and focus behavior.
#[component]
pub fn IconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] aria_label_signal: Option<Signal<String>>,
    #[prop(optional)] compact: bool,
    #[prop(optional)] tone: IconButtonTone,
    #[prop(optional)] shape: IconButtonShape,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
    #[prop(optional, into)] aria_pressed: Option<Signal<bool>>,
    #[prop(optional)] preserve_focus: bool,
    #[prop(optional)] subdued: bool,
) -> impl IntoView {
    let neutral = tone == IconButtonTone::Neutral;
    let accent = tone == IconButtonTone::Accent;
    let danger = tone == IconButtonTone::Danger;
    let rounded = shape == IconButtonShape::Rounded;
    let circle = shape == IconButtonShape::Circle;
    let aria_label = StoredValue::new(aria_label);

    view! {
        <button
            type="button"
            class="grid h-touch-target w-touch-target place-items-center border border-line bg-surface cursor-pointer motion-safe:transition-transform motion-safe:active:scale-95 focus:outline-none focus-visible:ring-2 disabled:cursor-default disabled:opacity-35"
            class:text-text=neutral
            class:text-accent=accent
            class=("hover:bg-surface2", neutral || accent)
            class=("disabled:hover:bg-surface", neutral || accent)
            class=("focus-visible:ring-accent", neutral || accent)
            class:text-danger=danger
            class=("hover:border-danger", danger)
            class=("disabled:hover:border-line", danger)
            class=("focus-visible:ring-danger", danger)
            class:flex-none=!compact
            class=("rounded-xl", !compact && rounded)
            class=("text-lg", !compact)
            class=("rounded-md", compact && rounded)
            class=("text-sm", compact)
            class:rounded-full=circle
            class:opacity-80=subdued
            data-testid=test_id
            aria-label=move || {
                aria_label_signal.map(|label| label.get()).or_else(|| aria_label.get_value())
            }
            prop:disabled=move || disabled.get()
            aria-busy=move || aria_busy.get().to_string()
            aria-pressed=move || aria_pressed.map(|pressed| pressed.get().to_string())
            on:mousedown=move |event| {
                if preserve_focus {
                    event.prevent_default();
                }
            }
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
