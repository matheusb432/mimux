use leptos::prelude::*;

#[component]
pub fn IconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional)] compact: bool,
    #[prop(optional)] danger: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
) -> impl IntoView {
    let class = match (compact, danger) {
        (false, false) => {
            "w-11 h-11 [flex:0_0_44px] rounded-[11px] grid place-items-center text-[18px] bg-surface border border-line text-text cursor-pointer transition-[transform,background-color,border-color] duration-150 hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent active:scale-[0.96]"
        }
        (false, true) => {
            "w-11 h-11 [flex:0_0_44px] rounded-[11px] grid place-items-center text-[18px] bg-surface border border-line text-danger cursor-pointer transition-[transform,background-color,border-color] duration-150 hover:border-danger focus:outline-none focus-visible:ring-2 focus-visible:ring-danger active:scale-[0.96]"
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
            aria-busy=move || aria_busy.get().to_string()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
