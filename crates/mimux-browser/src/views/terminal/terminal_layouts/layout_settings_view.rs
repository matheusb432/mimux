use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::ui::{
        card::Card, chevron::Chevron, icon_tile::IconTile, list_item_text::ListItemText,
        lucide_icon::LucideIcon, settings_row::SettingsRow,
    },
};

#[component]
pub(crate) fn TerminalLayoutSettingsLink() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let layouts = super::api::use_terminal_layouts();
    let summary = Signal::derive(move || match layouts.get() {
        Some(Ok(catalog)) => catalog
            .layouts()
            .iter()
            .filter(|layout| layout.id() == catalog.default_layout_id())
            .map(|layout| layout.configuration().title().as_ref())
            .collect::<String>(),
        Some(Err(_)) => t_string!(i18n, terminal_layouts.load_failed).to_owned(),
        None => t_string!(i18n, terminal_layouts.loading).to_owned(),
    });
    view! {
        <Card>
            <SettingsRow
                test_id="terminal-layout-settings-row"
                on_click=Callback::new(move |()| navigation.settings.terminal_layout_settings())
            >
                <IconTile>
                    <LucideIcon icon=icondata::LuLayers size=20 />
                </IconTile>
                <ListItemText>
                    <span>{t_string!(i18n, terminal_layouts.settings_title)}</span>
                    <span>{move || summary.get()}</span>
                </ListItemText>
                <Chevron />
            </SettingsRow>
        </Card>
    }
}

#[component]
pub(crate) fn TerminalLayoutSettingsView() -> impl IntoView {
    view! { <super::layout_workspace::LayoutWorkspace /> }
}
