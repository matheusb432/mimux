use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{
    header_icon_button::{HeaderIconButton, HeaderIconButtonTone},
    lucide_icon::LucideIcon,
};

/// Renders a title bar with optional back and trailing actions.
///
/// `node_ref` supports gestures.
#[component]
pub fn AppBar(
    #[prop(into)] title: String,
    #[prop(optional)] title_visually_hidden: bool,
    #[prop(optional)] on_back: Option<Callback<()>>,
    #[prop(optional, into)] back_label: Option<String>,
    #[prop(optional)] node_ref: NodeRef<html::Div>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div
            node_ref=node_ref
            data-testid=test_ids::APP_BAR.value()
            class="flex items-center gap-3 border-b border-line px-3 pb-2 pt-safe-area-top-gutter touch-pan-y select-none"
        >
            {on_back
                .map(|cb| {
                    view! {
                        <span class="-ml-2 flex-none">
                            <HeaderIconButton
                                test_id=test_ids::APP_BAR_NAVIGATION.value()
                                tone=HeaderIconButtonTone::Accent
                                aria_label=back_label
                                    .unwrap_or_else(|| t_string!(i18n, common.back).to_owned())
                                on_click=cb
                            >
                                <LucideIcon icon=icondata::LuArrowLeft size=22 />
                            </HeaderIconButton>
                        </span>
                    }
                })}
            <span
                data-testid=test_ids::APP_BAR_TITLE.value()
                class:sr-only=title_visually_hidden
                class:flex-1=!title_visually_hidden
                class:min-w-0=!title_visually_hidden
                class:overflow-hidden=!title_visually_hidden
                class:text-ellipsis=!title_visually_hidden
                class:whitespace-nowrap=!title_visually_hidden
                class:text-base=!title_visually_hidden
                class:font-bold=!title_visually_hidden
                class:tracking-tight=!title_visually_hidden
            >
                {title}
            </span>
            {children.map(|c| c())}
        </div>
    }
}
