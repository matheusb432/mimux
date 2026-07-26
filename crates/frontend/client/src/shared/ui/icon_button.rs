use leptos::prelude::*;

#[component]
pub fn IconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional)] compact: bool,
    #[prop(optional)] danger: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let class = match (compact, danger) {
        (false, false) => {
            "w-[42px] h-[42px] [flex:0_0_42px] rounded-[9px] grid place-items-center text-[17px] bg-surface border border-line text-text cursor-pointer"
        }
        (false, true) => {
            "w-[42px] h-[42px] [flex:0_0_42px] rounded-[9px] grid place-items-center text-[17px] bg-surface border border-line text-danger cursor-pointer hover:border-danger"
        }
        (true, false) => {
            "grid place-items-center w-8 h-8 rounded-md border border-line bg-surface text-text text-sm cursor-pointer disabled:opacity-35 disabled:cursor-default"
        }
        (true, true) => {
            "grid place-items-center w-8 h-8 rounded-md border border-line bg-surface text-danger text-sm cursor-pointer hover:border-danger disabled:opacity-35 disabled:cursor-default"
        }
    };

    view! {
        <button
            class=class
            aria-label=aria_label
            prop:disabled=move || disabled.get()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
