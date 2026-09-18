use leptos::{html, prelude::*};
use leptos_use::{UseTimeoutFnReturn, use_timeout_fn};
use mimux_models::rgb_color::RgbColor;

use super::button::ButtonType;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonShape {
    #[default]
    Circle,
    RoundedSquare,
}

/// Selects the semantic tone of an [`IconButton`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonTone {
    /// Uses the application accent for interactive actions.
    #[default]
    Accent,
    /// Uses the danger color for destructive actions.
    Danger,
}

/// Selects the visual emphasis of an [`IconButton`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonVariant {
    /// Uses neutral emphasis for navigation and ordinary actions.
    #[default]
    Standard,
    /// Emphasizes confirmations and form submissions with color and heavier strokes.
    Primary,
}

impl IconButtonVariant {
    #[inline]
    const fn surface_class(self, tone: IconButtonTone) -> &'static str {
        match (self, tone) {
            (Self::Standard, IconButtonTone::Accent) => "ui-icon-button-standard-accent",
            (Self::Standard, IconButtonTone::Danger) => "ui-icon-button-standard-danger",
            (Self::Primary, IconButtonTone::Accent) => "ui-icon-button-primary-accent",
            (Self::Primary, IconButtonTone::Danger) => "ui-icon-button-primary-danger",
        }
    }
}

impl IconButtonTone {
    #[inline]
    const fn feedback_class(self) -> &'static str {
        match self {
            Self::Accent => "ui-icon-button-feedback-accent",
            Self::Danger => "ui-icon-button-feedback-danger",
        }
    }
}

/// Renders a circular icon-only action with shared tone, state, and focus behavior.
///
/// `button_type` and `form_id` let a header action submit a form elsewhere in the document.
#[component]
pub fn IconButton(
    children: Children,
    #[prop(optional)] on_click: Option<Callback<()>>,
    #[prop(optional)] button_type: ButtonType,
    #[prop(optional, into)] form_id: Option<String>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] aria_label_signal: Option<Signal<String>>,
    #[prop(optional, into)] aria_controls: MaybeProp<String>,
    #[prop(optional, into)] aria_expanded: MaybeProp<bool>,
    #[prop(optional)] node_ref: NodeRef<html::Button>,
    #[prop(optional)] compact: bool,
    #[prop(optional)] tone: IconButtonTone,
    #[prop(optional)] variant: IconButtonVariant,
    #[prop(optional, into)] test_id: MaybeProp<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
    #[prop(optional, into)] aria_pressed: MaybeProp<bool>,
    #[prop(optional, into)] autofocus: MaybeProp<bool>,
    #[prop(optional)] preserve_focus: bool,
    #[prop(optional)] subdued: bool,
    #[prop(optional)] shape: IconButtonShape,
    #[prop(optional, into)] color: Signal<Option<RgbColor>>,
) -> impl IntoView {
    let accent = tone == IconButtonTone::Accent;
    let danger = tone == IconButtonTone::Danger;
    let aria_label = StoredValue::new(aria_label);
    let UseTimeoutFnReturn {
        is_pending: feedback,
        start: show_feedback,
        stop: clear_feedback,
        ..
    } = use_timeout_fn(|()| {}, 300.0);
    let clear_feedback_on_key = clear_feedback.clone();

    view! {
        <button
            node_ref=node_ref
            type=button_type.as_html_type()
            form=form_id
            class="group/icon-button ui-icon-button"
            class=("focus-visible:ring-accent", accent)
            class=("focus-visible:ring-danger", danger)
            class=("text-lg", !compact)
            class=("text-sm", compact)
            data-subdued=subdued.then_some("true")
            data-shape=(shape == IconButtonShape::RoundedSquare).then_some("square")
            data-colored=move || color.get().is_some().then_some("true")
            style=move || color.get().map(|color| format!("--icon-button-color:{color}"))
            data-feedback=move || feedback.get().then_some("true")
            data-testid=move || test_id.get()
            aria-label=move || {
                aria_label_signal.map(|label| label.get()).or_else(|| aria_label.get_value())
            }
            aria-controls=move || aria_controls.get()
            aria-expanded=move || aria_expanded.get().map(|expanded| expanded.to_string())
            prop:disabled=move || disabled.get() || aria_busy.get()
            aria-busy=move || aria_busy.get().to_string()
            aria-pressed=move || aria_pressed.get().map(|pressed| pressed.to_string())
            autofocus=move || autofocus.get().unwrap_or(false)
            on:pointerdown=move |_| clear_feedback()
            on:keydown=move |event| {
                if !event.repeat() && matches!(event.key().as_str(), "Enter" | " ") {
                    clear_feedback_on_key();
                }
            }
            on:mousedown=move |event| {
                if preserve_focus {
                    event.prevent_default();
                }
            }
            on:click=move |_| {
                show_feedback(());
                if let Some(on_click) = on_click.as_ref() {
                    on_click.run(());
                }
            }
        >
            <IconButtonSurface tone variant>
                <span class:hidden=move || aria_busy.get()>{children()}</span>
                <Show when=move || aria_busy.get()>
                    <span aria-hidden="true" class="ui-icon-button-spinner"></span>
                </Show>
            </IconButtonSurface>
        </button>
    }
}

#[component]
fn IconButtonSurface(
    children: Children,
    tone: IconButtonTone,
    variant: IconButtonVariant,
) -> impl IntoView {
    let presentation_classes = variant.surface_class(tone);
    let interaction_classes = tone.feedback_class();

    view! {
        <span
            class:font-bold=variant == IconButtonVariant::Primary
            class=("[--lucide-stroke-width:2.75]", variant == IconButtonVariant::Primary)
            class=format!("ui-icon-button-surface {presentation_classes} {interaction_classes}")
        >
            <span
                aria-hidden="true"
                class="ui-icon-button-wash"
                class=("bg-accent/15", tone == IconButtonTone::Accent)
                class=("bg-danger/15", tone == IconButtonTone::Danger)
            ></span>
            <span class="relative grid place-items-center">{children()}</span>
        </span>
    }
}
