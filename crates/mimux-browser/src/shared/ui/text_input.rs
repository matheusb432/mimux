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
    #[prop(optional)] surface: TextInputSurface,
    #[prop(optional)] size: TextInputSize,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] error: Option<Signal<Option<String>>>,
    #[prop(optional)] required: bool,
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
        <div class="w-full">
            <div class="relative w-full">
                <input
                    id=id
                    name=name
                    node_ref=node_ref
                    data-testid=test_id
                    type=input_type.as_html_type()
                    class=format!(
                        "peer block w-full cursor-text appearance-none border border-line text-text outline-none placeholder:text-faint focus:border-accent focus:outline-none focus-visible:ring-2 focus-visible:ring-accent/25 disabled:cursor-default disabled:opacity-60 {}",
                        match size {
                            TextInputSize::Standard => "min-h-touch-target px-3 py-2 text-input",
                            TextInputSize::Compact => "h-8 px-2 py-1 text-xs",
                        },
                    )
                    class=("rounded-lg", inset)
                    class=("bg-bg", inset)
                    class=("rounded-xl", raised)
                    class=("bg-surface", raised)
                    class:pl-10=has_leading
                    aria-label=aria_label
                    aria-invalid=move || has_error.get().then_some("true")
                    aria-describedby=move || {
                        if has_error.get() { error_description_id.clone() } else { None }
                    }
                    placeholder=placeholder
                    autofocus=autofocus
                    maxlength=(max_length > 0).then_some(max_length)
                    prop:required=required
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
                    class="pointer-events-none absolute inset-0 border border-danger opacity-0 duration-150 motion-safe:transition-opacity motion-reduce:transition-none peer-focus-visible:ring-2 peer-focus-visible:ring-danger/25"
                    class=("rounded-lg", inset)
                    class=("rounded-xl", raised)
                    class:opacity-100=move || has_error.get()
                    aria-hidden="true"
                ></span>
                {leading
                    .map(|children| {
                        view! {
                            <span class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-faint">
                                {children()}
                            </span>
                        }
                    })}
            </div>
            {error.map(|message| view! { <FieldError id=error_id message /> })}
        </div>
    }
}
