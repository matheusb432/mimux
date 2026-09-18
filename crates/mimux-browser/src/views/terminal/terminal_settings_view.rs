use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::ui::{
        app_bar::AppBar,
        card::Card,
        eyebrow::Eyebrow,
        icon_button::IconButton,
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        note::Note,
        radio_indicator::RadioIndicator,
        screen::Screen,
        screen_body::{ScreenBody, ScreenBodyPresentation},
        settings_row::SettingsRow,
    },
    views::terminal::terminal_settings::{
        terminal_settings_model::TerminalTheme, terminal_settings_storage::TerminalSettingsContext,
        terminal_theme_palette::colors_for,
    },
};

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "Leptos settings screen keeps one reactive form boundary in a single view macro"
)]
pub(crate) fn TerminalSettingsView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let settings = expect_context::<TerminalSettingsContext>();
    let font_size = move || settings.settings.get().font_size().as_px().to_string();
    let decrease_font = move |()| {
        let next = settings.settings.get_untracked().font_size().step(-1);
        settings.set_font_size.run(next);
    };
    let increase_font = move |()| settings.step_font_size.run(1);

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, terminal_settings.title)
                back_label=t_string!(i18n, common.settings)
                on_back=Callback::new(move |()| app_navigation.settings.application())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <super::terminal_layouts::layout_settings_view::TerminalLayoutSettingsLink />
                <Eyebrow>{t_string!(i18n, terminal_settings.theme)}</Eyebrow>
                <Card role="radiogroup" aria_label=t_string!(i18n, terminal_settings.theme_group)>
                    <For each=move || TerminalTheme::ALL.to_vec() key=|theme| theme.id() let:theme>
                        {
                            let selected = Signal::derive(move || {
                                settings.settings.get().terminal_theme() == theme
                            });
                            let colors = colors_for(theme);
                            let terminal_bg = colors.background.to_string();
                            let terminal_text = colors.foreground.to_string();
                            let theme_tag = t_string!(i18n, terminal_settings.theme_dark);
                            let bars = [
                                colors.ansi[1],
                                colors.ansi[2],
                                colors.ansi[3],
                                colors.ansi[4],
                                colors.ansi[5],
                                colors.ansi[6],
                            ];
                            view! {
                                <SettingsRow
                                    selected=selected
                                    role="radio"
                                    aria_checked=selected
                                    aria_label=theme.label()
                                    on_click=Callback::new(move |()| {
                                        settings.set_terminal_theme.run(theme);
                                    })
                                >
                                    <span
                                        aria-hidden="true"
                                        class="terminal-palette-preview"
                                        style=("background-color", terminal_bg)
                                    >
                                        <span
                                            class="font-mono text-caption leading-none"
                                            style=("color", terminal_text)
                                        >
                                            "~$"
                                        </span>
                                        {bars
                                            .into_iter()
                                            .map(|c| {
                                                view! {
                                                    <span
                                                        class="terminal-palette-swatch"
                                                        style=("background-color", c)
                                                    ></span>
                                                }
                                            })
                                            .collect_view()}
                                    </span>
                                    <ListItemText>
                                        <span>{theme.label()}</span>
                                        <span>{theme_tag}</span>
                                    </ListItemText>
                                    <RadioIndicator active=selected />
                                </SettingsRow>
                            }
                        }
                    </For>
                </Card>
                <Note>{t_string!(i18n, terminal_settings.live_update_hint)}</Note>

                <Eyebrow>{t_string!(i18n, terminal_settings.font_size)}</Eyebrow>
                <Card>
                    <SettingsRow>
                        <ListItemText>
                            <span>{t_string!(i18n, terminal_settings.terminal_font)}</span>
                            <span>{t_string!(i18n, terminal_settings.live_update_hint)}</span>
                        </ListItemText>
                        <IconButton
                            on_click=Callback::new(decrease_font)
                            aria_label=t_string!(i18n, terminal_settings.decrease_font_size)
                        >
                            <LucideIcon icon=icondata::LuMinus size=18 />
                        </IconButton>
                        <span aria-label=t_string!(
                            i18n, terminal_settings.font_size_value
                        )>{font_size}</span>
                        <IconButton
                            on_click=Callback::new(increase_font)
                            aria_label=t_string!(i18n, terminal_settings.increase_font_size)
                        >
                            <LucideIcon icon=icondata::LuPlus size=18 />
                        </IconButton>
                    </SettingsRow>
                </Card>
                {move || {
                    if settings.issues.get().is_empty() {
                        ().into_any()
                    } else {
                        view! { <Note>{t_string!(i18n, terminal_settings.repaired)}</Note> }
                            .into_any()
                    }
                }}

            </ScreenBody>
        </Screen>
    }
}
