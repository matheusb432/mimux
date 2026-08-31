use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        theme::{
            application_theme_context::ThemeContext,
            application_theme_palette::{BUILTINS, resolve_theme_id},
        },
        ui::{
            app_bar::AppBar,
            card::Card,
            eyebrow::Eyebrow,
            link_row::LinkRow,
            list_item_text::ListItemText,
            note::Note,
            radio_indicator::RadioIndicator,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
        },
    },
};

#[component]
pub(crate) fn ApplicationSettingsView() -> impl IntoView {
    let i18n = use_i18n();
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
                    <ListItemText>
                        <span>{label}</span>
                    </ListItemText>
                    <RadioIndicator active=selected />
                </SettingsRow>
            }
        })
        .collect_view();

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, application_settings.title)
                on_back=Callback::new(move |()| app_navigation.settings.back())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>{t_string!(i18n, application_settings.appearance_theme)}</Eyebrow>
                <Card
                    role="radiogroup"
                    aria_label=t_string!(i18n, application_settings.application_theme)
                >
                    {rows}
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
