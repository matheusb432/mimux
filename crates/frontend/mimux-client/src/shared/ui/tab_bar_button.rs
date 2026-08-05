use leptos::prelude::*;

/// Renders a bottom navigation tab.
#[component]
pub fn TabBarButton(
    #[prop(into)] label: String,
    icon: icondata::Icon,
    active: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <button
            data-testid=test_id
            class="flex-1 flex flex-col gap-0.5 items-center justify-center px-2 py-1 text-[10px] font-bold tracking-[0.08em] uppercase bg-transparent border-0 cursor-pointer transition-colors duration-150 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
            class:text-accent=move || active.get()
            class:text-dim=move || !active.get()
            on:click=move |_| on_click.run(())
        >
            <super::LucideIcon icon=icon size=20 />
            <span>{label}</span>
        </button>
    }
}
