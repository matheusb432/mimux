use leptos::prelude::*;

#[component]
pub fn SelectionList(
    children: Children,
    #[prop(optional)] filter: Option<ViewFn>,
) -> impl IntoView {
    view! {
        <div class="ui-selection-list">
            {filter
                .map(|filter| view! { <div class="ui-selection-list-filter">{filter.run()}</div> })}
            <div class="ui-selection-list-body">{children()}</div>
        </div>
    }
}
