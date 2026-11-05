use leptos::prelude::*;
use mimux_models::apps::items::AppIcon;

use crate::shared::ui::lucide_icon::LucideIcon;

/// An app's mark: its icon, always drawn as an image so an SVG's scripts never run, or a generic
/// mark while it has none.
#[component]
pub(crate) fn AppMark(
    #[prop(into)] icon: Signal<Option<AppIcon>>,
    #[prop(default = 16)] size: u8,
) -> impl IntoView {
    let source = Memo::new(move |_| icon.with(|icon| icon.as_ref().and_then(icon_data_url)));
    let style = format!("--app-mark-size:{size}px");
    move || {
        let style = style.clone();
        match source.get() {
            Some(source) => {
                view! { <img class="app-mark" style=style src=source alt="" aria-hidden="true" /> }
                    .into_any()
            }
            None => view! {
                <span class="app-mark app-mark-generic" style=style aria-hidden="true">
                    <LucideIcon icon=icondata::LuAppWindow size />
                </span>
            }
            .into_any(),
        }
    }
}

fn icon_data_url(icon: &AppIcon) -> Option<String> {
    // `btoa` reads each character below U+0100 as one byte.
    let bytes = icon
        .bytes()
        .iter()
        .map(|&byte| char::from(byte))
        .collect::<String>();
    let encoded = window().btoa(&bytes).ok()?;
    Some(format!(
        "data:{};base64,{encoded}",
        icon.format().media_type()
    ))
}
