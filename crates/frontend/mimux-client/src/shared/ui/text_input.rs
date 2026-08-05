use leptos::{ev::KeyboardEvent, html, prelude::*};

/// Selects the browser input behavior of a [`TextInput`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputType {
    /// Accepts general single-line text.
    #[default]
    Text,
    /// Exposes browser search-input behavior.
    Search,
}

impl TextInputType {
    fn as_html_type(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Search => "search",
        }
    }
}

/// Selects the surface treatment of a [`TextInput`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputSurface {
    /// Places the input on the recessed application background.
    #[default]
    Inset,
    /// Places the input on a raised surface.
    Raised,
}

/// Renders a controlled single-line text field with shared styling and accessibility behavior.
///
/// `value` is the source of truth. Use `leading` for a decorative icon and `node_ref` when a
/// consumer must focus the underlying input.
#[component]
pub fn TextInput(
    value: RwSignal<String>,
    #[prop(into)] placeholder: String,
    #[prop(into)] aria_label: String,
    #[prop(optional)] input_type: TextInputType,
    #[prop(optional)] surface: TextInputSurface,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] autofocus: bool,
    #[prop(optional)] node_ref: NodeRef<html::Input>,
    #[prop(optional)] on_keydown: Option<Callback<KeyboardEvent>>,
    #[prop(optional)] leading: Option<Children>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let has_leading = leading.is_some();
    let inset = surface == TextInputSurface::Inset;
    let raised = surface == TextInputSurface::Raised;

    view! {
        <div class="relative w-full">
            <input
                node_ref=node_ref
                data-testid=test_id
                type=input_type.as_html_type()
                class="block min-h-touch-target w-full cursor-text appearance-none border border-line px-3 py-2 text-input text-text outline-none placeholder:text-faint transition-colors duration-150 focus:border-accent focus:outline-none focus-visible:ring-2 focus-visible:ring-accent/25 disabled:cursor-default disabled:opacity-60"
                class=("rounded-lg", inset)
                class=("bg-bg", inset)
                class=("rounded-xl", raised)
                class=("bg-surface", raised)
                class:pl-10=has_leading
                aria-label=aria_label
                placeholder=placeholder
                autofocus=autofocus
                prop:disabled=move || disabled.get()
                prop:value=move || value.get()
                on:input=move |event| value.set(event_target_value(&event))
                on:keydown=move |event| {
                    if let Some(callback) = on_keydown.as_ref() {
                        callback.run(event);
                    }
                }
            />
            {leading
                .map(|children| {
                    view! {
                        <span class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-faint">
                            {children()}
                        </span>
                    }
                })}
        </div>
    }
}
