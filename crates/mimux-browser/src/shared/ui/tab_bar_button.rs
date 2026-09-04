use leptos::prelude::*;

/// Renders a bottom navigation tab.
#[component]
pub fn TabBarButton(
    #[prop(into)] label: Signal<String>,
    icon: icondata::Icon,
    active: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <button
            data-testid=test_id
            class="flex flex-1 flex-col items-center justify-center gap-0.5 border-0 bg-transparent px-2 py-1 text-micro font-bold tracking-widest uppercase cursor-pointer hover:bg-surface focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
            class:text-accent=move || active.get()
            class:text-dim=move || !active.get()
            on:click=move |_| on_click.run(())
        >
            <super::lucide_icon::LucideIcon icon=icon size=20 />
            <span>{move || label.get()}</span>
        </button>
    }
}
