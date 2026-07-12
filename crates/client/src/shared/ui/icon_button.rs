use leptos::prelude::*;

/// Square icon button.
#[component]
pub fn IconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional, into)] aria_label: Option<String>,
) -> impl IntoView {
    view! {
        <button
            class="w-[42px] h-[42px] [flex:0_0_42px] rounded-[9px] grid place-items-center text-[17px] bg-surface border border-line text-text cursor-pointer"
            aria-label=aria_label
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
