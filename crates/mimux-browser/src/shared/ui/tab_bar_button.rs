use leptos::prelude::*;

/// Renders a bottom navigation tab.
#[component]
pub fn TabBarButton(
    #[prop(into)] label: Signal<String>,
    icon: icondata::Icon,
    active: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] badge: ViewFnOnce,
) -> impl IntoView {
    view! {
        <button
            data-testid=test_id
            class="ui-tab-bar-button"
            class:text-accent=move || active.get()
            class:text-dim=move || !active.get()
            on:click=move |_| on_click.run(())
        >
            <span class="relative grid place-items-center">
                <super::lucide_icon::LucideIcon icon=icon size=20 />
                {badge.run()}
            </span>
            <span>{move || label.get()}</span>
        </button>
    }
}
