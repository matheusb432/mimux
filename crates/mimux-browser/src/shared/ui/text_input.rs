use leptos::{ev::KeyboardEvent, html, prelude::*};

use super::field_error::FieldError;

/// Selects the browser input behavior of a [`TextInput`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputType {
    /// Accepts general single-line text.
    #[default]
    Text,
    /// Exposes browser search-input behavior.
    Search,
    /// Opens the platform's web-address keyboard without automatic capitalization.
    Url,
}

impl TextInputType {
    #[inline]
    const fn as_html_type(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Search => "search",
            Self::Url => "url",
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputSize {
    #[default]
    Standard,
    Compact,
}

/// Renders a controlled single-line text field with shared styling and accessibility behavior.
///
/// `value` is the source of truth and `on_input` owns updates. Use `leading` for a decorative icon
/// and `node_ref` when a consumer must focus the underlying input. Supplying a field-specific
/// `error` reserves a stable validation line; pass a stable `id` so the rendered message describes
/// only this input. `required` and `max_length` expose caller validation through native input
/// behavior.
#[component]
pub fn TextInput(
    #[prop(into)] value: Signal<String>,
    on_input: Callback<String>,
    #[prop(into)] placeholder: String,
    #[prop(into)] aria_label: String,
    #[prop(optional, into)] id: Option<String>,
    #[prop(optional, into)] name: Option<String>,
    #[prop(optional)] input_type: TextInputType,
    #[prop(optional, into)] input_mode: Option<String>,
    #[prop(optional, into)] autocomplete: Option<String>,
    #[prop(optional)] surface: TextInputSurface,
    #[prop(optional)] size: TextInputSize,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] error: Option<Signal<Option<String>>>,
    #[prop(optional)] required: bool,
    #[prop(optional)] read_only: bool,
    #[prop(optional)] max_length: usize,
    #[prop(optional)] autofocus: bool,
    #[prop(optional)] node_ref: NodeRef<html::Input>,
    #[prop(optional)] on_keydown: Option<Callback<KeyboardEvent>>,
    #[prop(optional)] leading: Option<Children>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let has_leading = leading.is_some();
    let inset = surface == TextInputSurface::Inset;
    let raised = surface == TextInputSurface::Raised;
    let has_error = Signal::derive(move || {
        error
            .as_ref()
            .is_some_and(|message| message.with(Option::is_some))
    });
    let error_id = error
        .as_ref()
        .and_then(|_| id.as_ref().map(|id| format!("{id}-error")));
    let error_description_id = error_id.clone();

    view! {
        <div class="ui-text-field" data-feedback=error.is_some().then_some("true")>
            <div class="ui-text-field-control">
                <input
                    id=id
                    name=name
                    node_ref=node_ref
                    data-testid=test_id
                    type=input_type.as_html_type()
                    inputmode=input_mode
                    autocomplete=autocomplete
                    class="ui-text-input"
                    class:ui-text-input-standard=size == TextInputSize::Standard
                    class:ui-text-input-compact=size == TextInputSize::Compact
                    class:ui-text-input-inset=inset
                    class:ui-text-input-raised=raised
                    class:ui-text-input-with-leading=has_leading
                    aria-label=aria_label
                    aria-invalid=move || has_error.get().then_some("true")
                    aria-describedby=move || {
                        if has_error.get() { error_description_id.clone() } else { None }
                    }
                    placeholder=placeholder
                    autofocus=autofocus
                    maxlength=(max_length > 0).then_some(max_length)
                    prop:required=required
                    readonly=read_only
                    prop:disabled=move || disabled.get()
                    prop:value=move || value.get()
                    on:input=move |event| {
                        on_input.run(event_target_value(&event));
                    }
                    on:keydown=move |event| {
                        if let Some(callback) = on_keydown.as_ref() {
                            callback.run(event);
                        }
                    }
                />
                <span
                    class="ui-text-input-error-overlay"
                    class:ui-text-input-error-overlay-inset=inset
                    class:ui-text-input-error-overlay-raised=raised
                    aria-hidden="true"
                ></span>
                {leading
                    .map(|children| {
                        view! { <span class="ui-text-input-leading">{children()}</span> }
                    })}
            </div>
            {error.map(|message| view! { <FieldError id=error_id message /> })}
        </div>
    }
}
