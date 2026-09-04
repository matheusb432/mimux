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
        <label
            for=for_id
            class="flex min-w-0 flex-1 flex-col gap-0.5 text-sm font-semibold text-text"
        >
            {move || label.get()}
            {hint
                .map(|hint| {
                    view! {
                        <span class="text-xs font-normal text-faint">{move || hint.get()}</span>
                    }
                })}
        </label>
    }
}
