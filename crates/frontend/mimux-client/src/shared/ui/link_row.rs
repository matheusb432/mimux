use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

use super::{chevron::Chevron, field_label::FieldLabel, settings_row::SettingsRow};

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
            <FieldLabel label=label hint=hint />
            <Chevron />
        </SettingsRow>
    }
}
