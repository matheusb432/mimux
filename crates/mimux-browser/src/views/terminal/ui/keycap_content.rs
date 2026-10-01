use leptos::prelude::*;
use mimux_models::rgb_color::RgbColor;

use crate::shared::ui::lucide_icon::LucideIcon;

#[component]
pub(crate) fn TerminalActionKeycapContent(
    icon: icondata::Icon,
    color: Option<RgbColor>,
) -> impl IntoView {
    view! {
        <span aria-hidden="true">
            <LucideIcon icon color size=18 />
        </span>
    }
}
