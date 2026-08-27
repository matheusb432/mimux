use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

use super::{chevron::Chevron, list_item_text::ListItemText, settings_row::SettingsRow};

/// Renders a row button that navigates to another screen.
#[component]
pub fn LinkRow(
    #[prop(into)] label: String,
    #[prop(into)] hint: String,
    on_click: Callback<()>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let test_id = test_id.unwrap_or_else(|| test_ids::SETTINGS_ROW.value().to_owned());

    view! {
        <SettingsRow test_id=test_id on_click=on_click>
            <ListItemText>
                <span>{label}</span>
                <span>{hint}</span>
            </ListItemText>
            <Chevron />
        </SettingsRow>
    }
}
