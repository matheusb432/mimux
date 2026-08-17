use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use crate::{
    app::application_navigation::use_app_navigation,
    entities::terminal_settings::{
        terminal_settings_model::{ShortcutMove, TerminalTheme, TerminalThemeTag},
        terminal_settings_storage::TerminalSettingsContext,
        terminal_theme_palette::colors_for,
    },
    shared::ui::{
        app_bar::AppBar,
        button::{Button, ButtonSize, ButtonVariant},
        card::Card,
        eyebrow::{Eyebrow, Overline},
        field_label::FieldLabel,
        icon_button::IconButton,
        lucide_icon::LucideIcon,
        note::Note,
        radio_indicator::RadioIndicator,
        radio_toggle::RadioToggle,
        screen::Screen,
        screen_body::{ScreenBody, ScreenBodyPresentation},
        settings_row::SettingsRow,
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
    let shortcuts_editing = RwSignal::new(false);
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
                            let theme_tag = match theme.tag() {
                                TerminalThemeTag::Dark => {
                                    t_string!(i18n, terminal_settings.theme_dark)
                                }
                                TerminalThemeTag::Light => {
                                    t_string!(i18n, terminal_settings.theme_light)
                                }
                            };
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
                                        class="flex w-23 flex-none items-center gap-1 overflow-hidden rounded-md px-2 py-1 ring-1 ring-text/20"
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
                                                        class="inline-block h-3 w-1.5 rounded-xs"
                                                        style=("background-color", c)
                                                    ></span>
                                                }
                                            })
                                            .collect_view()}
                                    </span>
                                    <FieldLabel label=theme.label() hint=theme_tag />
                                    <RadioIndicator active=selected />
                                </SettingsRow>
                            }
                        }
                    </For>
                </Card>
                <Note>{t_string!(i18n, terminal_settings.opens_hint)}</Note>

                <Eyebrow>{t_string!(i18n, terminal_settings.font_size)}</Eyebrow>
                <Card>
                    <SettingsRow>
                        <FieldLabel
                            label=t_string!(i18n, terminal_settings.terminal_font)
                            hint=t_string!(i18n, terminal_settings.opens_hint)
                        />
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

                <div class="mt-2 flex min-h-11 items-center justify-between px-1">
                    <Overline>{t_string!(i18n, terminal_settings.shortcuts)}</Overline>
                    <Button
                        size=ButtonSize::Compact
                        variant=ButtonVariant::AccentSubtle
                        aria_pressed=shortcuts_editing
                        on_click=Callback::new(move |()| {
                            shortcuts_editing.update(|editing| *editing = !*editing);
                        })
                    >
                        {move || {
                            if shortcuts_editing.get() {
                                t_string!(i18n, common.done)
                            } else {
                                t_string!(i18n, common.edit)
                            }
                        }}
                    </Button>
                </div>
                <Card>
                    <For
                        each=move || settings.settings.get().shortcuts().slots().to_vec()
                        key=|slot| slot.id().to_string()
                        let:slot
                    >
                        {
                            let id = slot.id();
                            let label = id.label();
                            let can_move_up = move || {
                                settings
                                    .settings
                                    .with(|current| {
                                        current.shortcuts().can_move(id, ShortcutMove::Up)
                                    })
                            };
                            let can_move_down = move || {
                                settings
                                    .settings
                                    .with(|current| {
                                        current.shortcuts().can_move(id, ShortcutMove::Down)
                                    })
                            };
                            view! {
                                <SettingsRow>
                                    <FieldLabel label=label />
                                    {move || {
                                        if shortcuts_editing.get() {
                                            view! {
                                                <IconButton
                                                    compact=true
                                                    on_click=Callback::new(move |()| {
                                                        if settings
                                                            .settings
                                                            .with(|current| {
                                                                current.shortcuts().can_move(id, ShortcutMove::Up)
                                                            })
                                                        {
                                                            settings.move_shortcut.run((id, ShortcutMove::Up));
                                                        }
                                                    })
                                                    aria_label=t_string!(
                                                        i18n,
                                                        terminal_settings.move_shortcut_up,
                                                        label = label,
                                                    )
                                                    disabled=Signal::derive(move || !can_move_up())
                                                >
                                                    <LucideIcon icon=icondata::LuChevronUp size=17 />
                                                </IconButton>
                                                <IconButton
                                                    compact=true
                                                    on_click=Callback::new(move |()| {
                                                        if settings
                                                            .settings
                                                            .with(|current| {
                                                                current.shortcuts().can_move(id, ShortcutMove::Down)
                                                            })
                                                        {
                                                            settings.move_shortcut.run((id, ShortcutMove::Down));
                                                        }
                                                    })
                                                    aria_label=t_string!(
                                                        i18n,
                                                        terminal_settings.move_shortcut_down,
                                                        label = label,
                                                    )
                                                    disabled=Signal::derive(move || !can_move_down())
                                                >
                                                    <LucideIcon icon=icondata::LuChevronDown size=17 />
                                                </IconButton>
                                                <RadioToggle
                                                    active=Signal::derive(move || {
                                                        settings
                                                            .settings
                                                            .with(|current| { current.shortcuts().is_enabled(id) })
                                                            .unwrap_or(false)
                                                    })
                                                    aria_label=t_string!(
                                                        i18n,
                                                        terminal_settings.toggle_shortcut,
                                                        label = label,
                                                    )
                                                    on_click=Callback::new(move |()| {
                                                        settings.toggle_shortcut.run(id);
                                                    })
                                                />
                                            }
                                                .into_any()
                                        } else {
                                            view! {
                                                <span class="text-micro font-semibold text-faint">
                                                    {move || {
                                                        if settings
                                                            .settings
                                                            .with(|current| { current.shortcuts().is_enabled(id) })
                                                            .unwrap_or(false)
                                                        {
                                                            t_string!(i18n, common.visible)
                                                        } else {
                                                            t_string!(i18n, common.hidden)
                                                        }
                                                    }}
                                                </span>
                                            }
                                                .into_any()
                                        }
                                    }}
                                </SettingsRow>
                            }
                        }
                    </For>
                </Card>

                <Eyebrow>{t_string!(i18n, terminal_settings.scroll)}</Eyebrow>
                <Card>
                    <SettingsRow
                        aria_label=t_string!(i18n, terminal_settings.toggle_scroll_roller)
                        aria_pressed=Signal::derive(move || {
                            settings.settings.get().scroll_roller().is_enabled()
                        })
                        on_click=Callback::new(move |()| {
                            settings.toggle_scroll_roller.run(());
                        })
                    >
                        <FieldLabel
                            label=t_string!(i18n, terminal_settings.scroll_roller)
                            hint=t_string!(i18n, terminal_settings.scroll_roller_hint)
                        />
                        <RadioIndicator active=Signal::derive(move || {
                            settings.settings.get().scroll_roller().is_enabled()
                        }) />
                    </SettingsRow>
                </Card>
            </ScreenBody>
        </Screen>
    }
}
