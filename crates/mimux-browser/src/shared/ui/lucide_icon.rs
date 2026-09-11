use leptos::prelude::*;
use mimux_models::rgb_color::RgbColor;

/// Renders a Lucide icon with a two-pixel stroke unless its control sets a heavier weight.
#[component]
pub fn LucideIcon(
    icon: icondata::Icon,
    #[prop(default = 20)] size: u8,
    #[prop(optional_no_strip)] color: Option<RgbColor>,
) -> impl IntoView {
    let size = format!("{size}px");
    let style = color.map_or_else(
        || "display:block;stroke-width:var(--lucide-stroke-width,2)".to_owned(),
        |color| format!("display:block;stroke-width:var(--lucide-stroke-width,2);color:{color}"),
    );
    view! { <leptos_icons::Icon icon=icon width=size.clone() height=size style=style /> }
}
