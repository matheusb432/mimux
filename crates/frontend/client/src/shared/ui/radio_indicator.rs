use leptos::prelude::*;

pub(super) fn radio_class(active: bool) -> &'static str {
    if active {
        "w-5 h-5 flex-none rounded-full border-2 border-accent relative \
         after:content-[''] after:absolute after:inset-[3px] after:rounded-full after:bg-accent"
    } else {
        "w-5 h-5 flex-none rounded-full border-2 border-faint relative"
    }
}

/// Renders a passive radio-style circular indicator.
#[component]
pub fn RadioIndicator(active: Signal<bool>) -> impl IntoView {
    view! { <span class=move || radio_class(active.get())></span> }
}
