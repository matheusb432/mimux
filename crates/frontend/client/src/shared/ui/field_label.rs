use leptos::prelude::*;

/// Renders a label with an optional muted hint.
#[component]
pub fn FieldLabel(
    #[prop(into)] label: String,
    #[prop(optional, into)] hint: Option<String>,
) -> impl IntoView {
    view! {
        <span class="flex-1 flex flex-col gap-0.5 text-[14.5px] font-semibold">
            {label}
            {hint.map(|h| view! { <span class="text-[11px] font-normal text-faint">{h}</span> })}
        </span>
    }
}
