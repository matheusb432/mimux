use leptos::{html, prelude::*};

/// Renders a dialog's primary action button, in accent or danger tone.
#[component]
pub fn DialogActionButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional)] danger: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] loading: Signal<bool>,
    #[prop(optional)] node_ref: NodeRef<html::Button>,
) -> impl IntoView {
    let class = if danger {
        "inline-flex items-center justify-center gap-2 rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-danger border-danger text-bg2 disabled:opacity-40 disabled:cursor-default"
    } else {
        "inline-flex items-center justify-center gap-2 rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-accent border-accent text-bg2 disabled:opacity-40 disabled:cursor-default"
    };
    let children = children();

    view! {
        <button
            type="button"
            node_ref=node_ref
            class=class
            prop:disabled=move || disabled.get() || loading.get()
            aria-busy=move || loading.get().to_string()
            on:click=move |_| on_click.run(())
        >
            <span
                class="h-3.5 w-3.5 shrink-0 animate-spin rounded-full border-2 border-current border-r-transparent"
                class:invisible=move || !loading.get()
                aria-hidden="true"
            ></span>
            <span>{children}</span>
        </button>
    }
}
