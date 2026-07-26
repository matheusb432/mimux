use leptos::prelude::*;

/// Renders a bottom navigation tab.
#[component]
pub fn TabBarButton(
    #[prop(into)] label: String,
    active: Signal<bool>,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            class="flex-1 flex items-center justify-center px-2 pt-2.5 pb-3 text-[10.5px] font-bold tracking-[0.08em] uppercase bg-transparent border-0 cursor-pointer transition-colors duration-150"
            class:text-accent=move || active.get()
            class:text-dim=move || !active.get()
            on:click=move |_| on_click.run(())
        >
            {label}
        </button>
    }
}
