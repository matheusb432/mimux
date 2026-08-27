use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    entities::terminal_settings::{
        terminal_settings_model::{ShortcutMove, TerminalDirectionalControl, TerminalTheme},
        terminal_settings_storage::TerminalSettingsContext,
        terminal_theme_palette::colors_for,
    },
    shared::ui::{
        app_bar::AppBar,
        card::Card,
        eyebrow::{Eyebrow, Overline},
        field_label::FieldLabel,
        icon_button::{IconButton, IconButtonTone},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        note::Note,
        radio_indicator::RadioIndicator,
        radio_toggle::RadioToggle,
        screen::Screen,
        screen_body::{ScreenBody, ScreenBodyPresentation},
        select::{Select, SelectOption},
        settings_row::SettingsRow,
    },
};

#[component]
fn TerminalDirectionalControlSetting() -> impl IntoView {
    let i18n = use_i18n();
    let settings = expect_context::<TerminalSettingsContext>();
    let options = Memo::new(move |_| {
        TerminalDirectionalControl::ALL
            .into_iter()
            .map(|directional_control| {
                let label = match directional_control {
                    TerminalDirectionalControl::Joystick => {
                        t_string!(i18n, terminal_settings.directional_control_joystick)
                    }
                    TerminalDirectionalControl::Dpad => {
                        t_string!(i18n, terminal_settings.directional_control_dpad)
                    }
                    TerminalDirectionalControl::None => {
                        t_string!(i18n, terminal_settings.directional_control_none)
                    }
                };
                SelectOption::new(directional_control.id(), label, false)
            })
            .collect::<Vec<_>>()
    });
    let selected_value = Memo::new(move |_| {
        settings
            .settings
            .with(|settings| settings.directional_control().id().to_owned())
    });

    view! {
        <Eyebrow>{t_string!(i18n, terminal_settings.directional_control)}</Eyebrow>
        <Card>
            <SettingsRow>
                <FieldLabel
                    for_id="terminal-directional-control"
                    label=t_string!(i18n, terminal_settings.directional_control_label)
                    hint=t_string!(i18n, terminal_settings.directional_control_hint)
                />
                <div class="w-40 flex-none">
                    <Select
                        id="terminal-directional-control"
                        test_id=test_ids::TERMINAL_DIRECTIONAL_CONTROL.value()
                        options=options.into()
                        selected_value=selected_value.into()
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, terminal_settings.directional_control_select).to_owned()
                        })
                        on_change=Callback::new(move |value: String| {
                            let Ok(directional_control) = TerminalDirectionalControl::try_from(
                                value.as_str(),
                            ) else {
                                return;
                            };
                            settings.set_directional_control.run(directional_control);
                        })
                    />
                </div>
            </SettingsRow>
        </Card>
    }
}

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
    let shortcuts_edit_label = Signal::derive(move || {
        if shortcuts_editing.get() {
            t_string!(i18n, common.done).to_owned()
        } else {
            t_string!(i18n, common.edit).to_owned()
        }
    });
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
                <TerminalDirectionalControlSetting />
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
                    <IconButton
                        tone=IconButtonTone::Accent
                        aria_label_signal=shortcuts_edit_label
                        aria_pressed=shortcuts_editing
                        on_click=Callback::new(move |()| {
                            shortcuts_editing.update(|editing| *editing = !*editing);
                        })
                    >
                        <LucideIcon icon=icondata::LuPencil size=18 />
                    </IconButton>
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
                                    <ListItemText>
                                        <span>{label}</span>
                                    </ListItemText>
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

            </ScreenBody>
        </Screen>
    }
}
