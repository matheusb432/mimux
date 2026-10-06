use leptos::prelude::*;

use super::{field_error::FieldError, lucide_icon::LucideIcon};

/// Describes one value rendered by a [`Select`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    value: String,
    label: String,
    disabled: bool,
}

impl SelectOption {
    /// Creates an option with its native disabled state.
    pub fn new(value: impl Into<String>, label: impl Into<String>, disabled: bool) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled,
        }
    }
}

/// Selects how a [`Select`] occupies its surrounding layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectPresentation {
    /// Renders the canonical filled field surface.
    #[default]
    Field,
    /// Covers a caller-rendered surface while keeping the native picker as the interaction host.
    Overlay,
}

/// Renders a controlled native single-choice selector.
///
/// The browser or device owns the opened picker because the component renders semantic `select`
/// and `option` elements. `selected_value` remains the caller's source of truth. Field
/// presentation accepts a field-specific `error` to reserve a stable validation line; pass a
/// stable `id` so the rendered message describes only this selector. `required` exposes the
/// caller's validation contract through the native selector.
#[component]
pub fn Select(
    options: Signal<Vec<SelectOption>>,
    selected_value: Signal<String>,
    #[prop(into)] aria_label: Signal<String>,
    on_change: Callback<String>,
    #[prop(optional, into)] id: Option<String>,
    #[prop(optional, into)] name: Option<String>,
    #[prop(optional)] presentation: SelectPresentation,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] error: Option<Signal<Option<String>>>,
    #[prop(optional)] required: bool,
    #[prop(optional, into)] test_id: MaybeProp<String>,
) -> impl IntoView {
    let overlay = presentation == SelectPresentation::Overlay;
    let field = presentation == SelectPresentation::Field;
    let has_error = Signal::derive(move || {
        field
            && error
                .as_ref()
                .is_some_and(|message| message.with(Option::is_some))
    });
    let error_id = error
        .as_ref()
        .filter(|_| field)
        .and_then(|_| id.as_ref().map(|id| format!("{id}-error")));
    let error_description_id = error_id.clone();

    view! {
        <div class:ui-select-container-field=field class:ui-select-container-overlay=overlay>
            <div class:ui-select-field-wrapper=field class:ui-select-overlay-wrapper=overlay>
                <select
                    id=id
                    name=name
                    data-testid=move || test_id.get()
                    class="ui-select"
                    class:ui-select-field=field
                    class:ui-select-overlay=overlay
                    aria-label=move || aria_label.get()
                    aria-invalid=move || has_error.get().then_some("true")
                    aria-describedby=move || {
                        if has_error.get() { error_description_id.clone() } else { None }
                    }
                    prop:value=move || selected_value.get()
                    prop:required=required
                    prop:disabled=move || disabled.get() || options.with(Vec::is_empty)
                    on:change=move |event| {
                        let next_value = event_target_value(&event);
                        let available = options
                            .with_untracked(|options| {
                                options
                                    .iter()
                                    .any(|option| option.value == next_value && !option.disabled)
                            });
                        if available {
                            on_change.run(next_value);
                        }
                    }
                >
                    <SelectOptions options selected_value />
                </select>
                {field
                    .then(|| {
                        view! { <span class="ui-select-error-overlay" aria-hidden="true"></span> }
                    })}
                {field
                    .then(|| {
                        view! {
                            <span class="ui-select-chevron" aria-hidden="true">
                                <LucideIcon icon=icondata::LuChevronDown size=17 />
                            </span>
                        }
                    })}
            </div>
            {error.filter(|_| field).map(|message| view! { <FieldError id=error_id message /> })}
        </div>
    }
}

#[component]
fn SelectOptions(
    options: Signal<Vec<SelectOption>>,
    selected_value: Signal<String>,
) -> impl IntoView {
    view! {
        <For
            each=move || options.get().into_iter().enumerate()
            key=|(index, option)| {
                (*index, option.value.clone(), option.label.clone(), option.disabled)
            }
            children=move |(_, option)| {
                let option_value = option.value.clone();
                view! {
                    <option
                        value=option.value
                        prop:selected=move || selected_value.get() == option_value
                        prop:disabled=option.disabled
                    >
                        {option.label}
                    </option>
                }
            }
        />
    }
}
