use leptos::prelude::*;

/// Renders a dialog's primary action button, in accent or danger tone.
#[component]
pub fn DialogActionButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional)] danger: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let class = if danger {
        "rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-danger border-danger text-bg2 disabled:opacity-40 disabled:cursor-default"
    } else {
        "rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-accent border-accent text-bg2 disabled:opacity-40 disabled:cursor-default"
    };

    view! {
        <button
            type="button"
            class=class
            prop:disabled=move || disabled.get()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
