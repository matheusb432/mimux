use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::ui::{
        app_bar::AppBar,
        card::Card,
        eyebrow::Eyebrow,
        link_row::LinkRow,
        note::Note,
        screen::Screen,
        screen_body::{ScreenBody, ScreenBodyPresentation},
    },
};

#[component]
pub(crate) fn ApplicationSettingsView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, application_settings.title)
                on_back=Callback::new(move |()| app_navigation.settings.back())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>"Connections"</Eyebrow>
                <Card>
                    <LinkRow
                        label="Connect phone"
                        hint="Pair over Wi-Fi or optional Tailscale HTTPS"
                        on_click=Callback::new(move |()| app_navigation.settings.connections())
                    />
                </Card>
                <Eyebrow>{t_string!(i18n, application_settings.system_eyebrow)}</Eyebrow>
                <Card>
                    <LinkRow
                        label=t_string!(i18n, application_settings.system)
                        hint=t_string!(i18n, application_settings.system_hint)
                        test_id=test_ids::SYSTEM_SETTINGS_ROW.value()
                        on_click=Callback::new(move |()| app_navigation.settings.system())
                    />
                </Card>

                <Eyebrow>{t_string!(i18n, application_settings.terminal_eyebrow)}</Eyebrow>
                <Card>
                    <LinkRow
                        label=t_string!(i18n, application_settings.terminal)
                        hint=t_string!(i18n, application_settings.terminal_hint)
                        test_id=test_ids::TERMINAL_SETTINGS_ROW.value()
                        on_click=Callback::new(move |()| app_navigation.settings.terminal())
                    />
                </Card>

                <Eyebrow>{t_string!(i18n, application_settings.profiles_eyebrow)}</Eyebrow>
                <Card>
                    <LinkRow
                        label=t_string!(i18n, application_settings.profiles)
                        hint=t_string!(i18n, application_settings.profiles_hint)
                        test_id=test_ids::PROFILES_SETTINGS_ROW.value()
                        on_click=Callback::new(move |()| app_navigation.settings.profiles())
                    />
                </Card>

                <Eyebrow>{t_string!(i18n, application_settings.projects_eyebrow)}</Eyebrow>
                <Card>
                    <LinkRow
                        label=t_string!(i18n, application_settings.projects)
                        hint=t_string!(i18n, application_settings.projects_hint)
                        test_id=test_ids::PROJECTS_SETTINGS_ROW.value()
                        on_click=Callback::new(move |()| app_navigation.settings.projects())
                    />
                </Card>
                <Note>{t_string!(i18n, application_settings.saved_on_device)}</Note>
            </ScreenBody>
        </Screen>
    }
}
