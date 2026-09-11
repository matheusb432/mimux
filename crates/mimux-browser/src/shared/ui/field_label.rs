use leptos::prelude::*;

/// Labels a form control and optionally renders a muted hint.
///
/// Pass the same stable identifier to `for_id` and the control's `id`.
#[component]
pub fn FieldLabel(
    #[prop(into)] for_id: String,
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] hint: Option<Signal<String>>,
) -> impl IntoView {
    view! {
        <label for=for_id class="ui-field-label">
            {move || label.get()}
            {hint
                .map(|hint| {
                    view! { <span class="ui-field-hint">{move || hint.get()}</span> }
                })}
        </label>
    }
}
