use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

use crate::{
    app::use_app_navigation,
    shared::{
        theme::{BUILTINS, ThemeContext, resolve_theme_id},
        ui::{
            AppBar, Card, Eyebrow, FieldLabel, LinkRow, Note, RadioIndicator, Screen, ScreenBody,
            ScreenBodyPresentation, SettingsRow,
        },
    },
};

#[component]
pub fn ApplicationSettingsView() -> impl IntoView {
    let app_navigation = use_app_navigation();
    let theme = expect_context::<ThemeContext>();

    let active = move || resolve_theme_id(&theme.name.get());

    let rows = BUILTINS
        .iter()
        .map(|o| {
            let (id, label) = (o.id, o.label);
            let selected = Signal::derive(move || active() == id);
            view! {
                <SettingsRow
                    role="radio"
                    aria_checked=selected
                    on_click=Callback::new(move |()| theme.set_name.set(id.to_string()))
                >
                    // Resolve the preview against its own theme rather than the active theme.
                    <span data-theme=id class="w-4 h-4 rounded-full bg-accent"></span>
                    <FieldLabel label=label />
                    <RadioIndicator active=selected />
                </SettingsRow>
            }
        })
        .collect_view();

    view! {
        <Screen>
            <AppBar
                title="Settings"
                on_back=Callback::new(move |()| app_navigation.settings.back())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>"appearance · theme"</Eyebrow>
                <Card role="radiogroup" aria_label="Application theme">
                    {rows}
                </Card>

                <Eyebrow>"terminal"</Eyebrow>
                <Card>
                    <LinkRow
                        label="Terminal"
                        hint="font size and keyboard shortcuts"
                        test_id=test_ids::TERMINAL_SETTINGS_ROW.value()
                        on_click=Callback::new(move |()| app_navigation.settings.terminal())
                    />
                </Card>

                <Eyebrow>"profiles"</Eyebrow>
                <Card>
                    <LinkRow
                        label="Profiles"
                        hint="projects, file access, and tab appearance"
                        on_click=Callback::new(move |()| app_navigation.settings.profiles())
                    />
                </Card>
                <Note>"Settings are saved on this device."</Note>
            </ScreenBody>
        </Screen>
    }
}
