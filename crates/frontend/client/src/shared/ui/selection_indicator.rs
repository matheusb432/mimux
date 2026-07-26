use leptos::prelude::*;

/// Renders a circular selectable control.
#[component]
pub fn SelectionIndicator(
    active: Signal<bool>,
    #[prop(into)] aria_label: String,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            class=move || {
                if active.get() {
                    "w-5 h-5 flex-none self-center ml-3.5 rounded-full border-2 border-accent relative \
                 bg-transparent cursor-pointer after:content-[''] after:absolute after:inset-[3px] \
                 after:rounded-full after:bg-accent"
                } else {
                    "w-5 h-5 flex-none self-center ml-3.5 rounded-full border-2 border-faint relative \
                 bg-transparent cursor-pointer"
                }
            }
            aria-label=aria_label
            aria-pressed=move || active.get().to_string()
            on:click=move |_| on_click.run(())
        ></button>
    }
}
