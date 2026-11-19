use leptos::{html, prelude::*};
use leptos_use_timeout_fn::{UseTimeoutFnReturn, use_timeout_fn};
use mimux_models::rgb_color::RgbColor;

use super::{button::ButtonType, loading_ping::LoadingPing, spinner::Spinner};

const ICON_BUTTON_FEEDBACK_DURATION_MILLISECONDS: f64 = 300.0;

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

/// Selects what an [`IconButton`] shows in place of its icon while `aria_busy`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonBusyIndicator {
    /// A pulsing dot once the work outlasts a short delay, so brief work does not flicker.
    #[default]
    Ping,
    /// A turning ring at once, for work the owner started and watches, such as a push.
    Spinner,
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
    #[prop(optional)] busy_indicator: IconButtonBusyIndicator,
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
    } = use_timeout_fn(|()| {}, ICON_BUTTON_FEEDBACK_DURATION_MILLISECONDS);
    let clear_feedback_on_key = clear_feedback.clone();

    view! {
        <button
            node_ref=node_ref
            type=button_type.as_html_type()
            form=form_id
            class="ui-icon-button"
            class=("ui-icon-button-accent", accent)
            class=("ui-icon-button-danger", danger)
            class=("ui-icon-button-standard", !compact)
            class=("ui-icon-button-compact", compact)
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
                {match busy_indicator {
                    IconButtonBusyIndicator::Ping => {
                        view! {
                            <LoadingPing active=aria_busy inherit_color=true>
                                {children()}
                            </LoadingPing>
                        }
                            .into_any()
                    }
                    IconButtonBusyIndicator::Spinner => {
                        view! {
                            <span hidden=move || aria_busy.get()>{children()}</span>
                            <Spinner active=aria_busy />
                        }
                            .into_any()
                    }
                }}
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
            class:ui-icon-button-surface-primary=variant == IconButtonVariant::Primary
            class=format!("ui-icon-button-surface {presentation_classes} {interaction_classes}")
        >
            <span
                aria-hidden="true"
                class="ui-icon-button-wash"
                class=("ui-icon-button-wash-accent", tone == IconButtonTone::Accent)
                class=("ui-icon-button-wash-danger", tone == IconButtonTone::Danger)
            ></span>
            <span class="ui-icon-button-content">{children()}</span>
        </span>
    }
}
