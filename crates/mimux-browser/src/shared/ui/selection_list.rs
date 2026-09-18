use leptos::prelude::*;

#[component]
pub fn SelectionList(
    children: Children,
    #[prop(optional)] filter: Option<ViewFn>,
) -> impl IntoView {
    view! {
        <div class="flex min-h-0 flex-1 flex-col overflow-hidden">
            {filter.map(|filter| view! { <div class="shrink-0">{filter.run()}</div> })}
            <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain">{children()}</div>
        </div>
    }
}
