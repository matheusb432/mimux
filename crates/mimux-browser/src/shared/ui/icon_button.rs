use leptos::{html, prelude::*};
use leptos_use::{UseTimeoutFnReturn, use_timeout_fn};

use super::button::ButtonType;

/// Selects the semantic tone of an [`IconButton`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonTone {
    /// Uses the application accent for interactive actions.
    #[default]
    Accent,
    /// Uses the danger color for destructive actions.
    Danger,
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
    #[prop(optional, into)] test_id: MaybeProp<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
    #[prop(optional, into)] aria_pressed: MaybeProp<bool>,
    #[prop(optional)] preserve_focus: bool,
    #[prop(optional)] subdued: bool,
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
            class="group/icon-button isolate grid h-touch-target w-touch-target flex-none touch-manipulation place-items-center rounded-full border-0 bg-transparent p-0 cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-offset-2 focus-visible:ring-offset-surface disabled:cursor-default disabled:opacity-35"
            class:text-text=accent
            class:text-danger=danger
            class=("focus-visible:ring-accent", accent)
            class=("focus-visible:ring-danger", danger)
            class=("text-lg", !compact)
            class=("text-sm", compact)
            class:opacity-80=subdued
            data-feedback=move || feedback.get().then_some("true")
            data-testid=move || test_id.get()
            aria-label=move || {
                aria_label_signal.map(|label| label.get()).or_else(|| aria_label.get_value())
            }
            aria-controls=move || aria_controls.get()
            aria-expanded=move || aria_expanded.get().map(|expanded| expanded.to_string())
            prop:disabled=move || disabled.get()
            aria-busy=move || aria_busy.get().to_string()
            aria-pressed=move || aria_pressed.get().map(|pressed| pressed.to_string())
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
            <IconButtonSurface tone feedback>
                {children()}
            </IconButtonSurface>
        </button>
    }
}

#[component]
fn IconButtonSurface(
    children: Children,
    tone: IconButtonTone,
    feedback: Signal<bool>,
) -> impl IntoView {
    let interaction_classes = match tone {
        IconButtonTone::Accent => {
            "group-enabled/icon-button:group-active/icon-button:text-accent group-aria-pressed/icon-button:text-accent group-aria-expanded/icon-button:text-accent group-data-[feedback]/icon-button:text-accent"
        }
        IconButtonTone::Danger => {
            "group-enabled/icon-button:group-active/icon-button:text-danger group-aria-pressed/icon-button:text-danger group-aria-expanded/icon-button:text-danger group-data-[feedback]/icon-button:text-danger"
        }
    };

    view! {
        <span
            class=("motion-safe:animate-icon-button-release", move || feedback.get())
            class=format!(
                "pointer-events-none relative grid size-full place-items-center rounded-full border border-faint/40 bg-surface2 motion-safe:transition-transform motion-safe:duration-icon-button-release motion-safe:ease-icon-button-release motion-safe:group-enabled/icon-button:group-active/icon-button:animate-none motion-safe:group-enabled/icon-button:group-active/icon-button:scale-90 motion-safe:group-enabled/icon-button:group-active/icon-button:duration-icon-button-press motion-safe:group-enabled/icon-button:group-active/icon-button:ease-out group-enabled/icon-button:group-hover/icon-button:border-faint/70 {interaction_classes}",
            )
        >
            <span
                aria-hidden="true"
                class=("motion-safe:animate-icon-button-wash", move || feedback.get())
                class="absolute inset-1 rounded-full opacity-0 motion-safe:transition-opacity motion-safe:duration-icon-button-wash group-enabled/icon-button:group-active/icon-button:opacity-100 group-aria-pressed/icon-button:opacity-100 group-aria-expanded/icon-button:opacity-100 group-enabled/icon-button:group-active/icon-button:duration-0"
                class=("bg-accent/15", tone == IconButtonTone::Accent)
                class=("bg-danger/15", tone == IconButtonTone::Danger)
            ></span>
            <span class="relative grid place-items-center">{children()}</span>
        </span>
    }
}
