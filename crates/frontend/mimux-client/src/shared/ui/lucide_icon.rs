use leptos::prelude::*;

/// Renders a Lucide icon with the application's fixed two-pixel stroke.
#[component]
pub fn LucideIcon(icon: icondata::Icon, #[prop(default = 20)] size: u8) -> impl IntoView {
    let size = format!("{size}px");
    view! {
        <leptos_icons::Icon
            icon=icon
            width=size.clone()
            height=size
            style="display:block;stroke-width:2"
        />
    }
}
