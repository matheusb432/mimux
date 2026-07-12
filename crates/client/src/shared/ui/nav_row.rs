use leptos::prelude::*;

/// A navigable list-row header: a status dot, content, and a trailing chevron.
/// `titled` top-aligns the dot for a two-line heading (ex `.sess-top.sess-titled`).
#[component]
pub fn NavRow(children: Children, #[prop(optional)] titled: bool) -> impl IntoView {
    view! {
        <div class="flex items-center gap-[9px]" class:items-start=titled>
            <span
                class="w-[7px] h-[7px] rounded-full [flex:0_0_7px] bg-accent shadow-[0_0_7px_var(--accent)]"
                class=("mt-[5px]", titled)
            ></span>
            {children()}
            <span class="ml-auto text-faint text-[18px] font-light">"\u{203A}"</span>
        </div>
    }
}
