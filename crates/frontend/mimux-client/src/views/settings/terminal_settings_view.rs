use leptos::prelude::*;

use crate::{
    app::use_app_navigation,
    entities::terminal_settings::{
        ShortcutMove, TerminalSettingsContext, TerminalTheme, colors_for,
    },
    shared::ui::{
        AppBar, Button, ButtonSize, ButtonVariant, Card, Eyebrow, FieldLabel, IconButton,
        LucideIcon, Note, Overline, RadioIndicator, RadioToggle, Screen, ScreenBody,
        ScreenBodyPresentation, SettingsRow,
    },
};

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "Leptos settings screen keeps one reactive form boundary in a single view macro"
)]
pub fn TerminalSettingsView() -> impl IntoView {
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
                title="Terminal"
                back_label="Settings"
                on_back=Callback::new(move |()| app_navigation.settings.application())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>"theme"</Eyebrow>
                <Card role="radiogroup" aria_label="Terminal theme">
                    <For each=move || TerminalTheme::ALL.to_vec() key=|theme| theme.id() let:theme>
                        {
                            let selected = Signal::derive(move || {
                                settings.settings.get().terminal_theme() == theme
                            });
                            let colors = colors_for(theme);
                            let terminal_bg = colors.background.to_string();
                            let terminal_text = colors.foreground.to_string();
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
                                        class="flex items-center gap-1 rounded-md px-2 py-1 flex-none w-[92px] overflow-hidden ring-1 ring-black/20"
                                        style=("background-color", terminal_bg)
                                    >
                                        <span
                                            class="font-mono text-[11px] leading-none"
                                            style=("color", terminal_text)
                                        >
                                            "~$"
                                        </span>
                                        {bars
                                            .into_iter()
                                            .map(|c| {
                                                view! {
                                                    <span
                                                        class="inline-block w-1.5 h-3 rounded-[1px]"
                                                        style=("background-color", c)
                                                    ></span>
                                                }
                                            })
                                            .collect_view()}
                                    </span>
                                    <FieldLabel label=theme.label() hint=theme.tag().label() />
                                    <RadioIndicator active=selected />
                                </SettingsRow>
                            }
                        }
                    </For>
                </Card>
                <Note>"applies when a terminal opens"</Note>

                <Eyebrow>"font size"</Eyebrow>
                <Card>
                    <SettingsRow>
                        <FieldLabel label="Terminal font" hint="applies when a terminal opens" />
                        <IconButton
                            on_click=Callback::new(decrease_font)
                            aria_label="Decrease terminal font size"
                        >
                            <LucideIcon icon=icondata::LuMinus size=18 />
                        </IconButton>
                        <span aria-label="Terminal font size">{font_size}</span>
                        <IconButton
                            on_click=Callback::new(increase_font)
                            aria_label="Increase terminal font size"
                        >
                            <LucideIcon icon=icondata::LuPlus size=18 />
                        </IconButton>
                    </SettingsRow>
                </Card>
                {move || {
                    if settings.issues.get().is_empty() {
                        ().into_any()
                    } else {
                        view! { <Note>"Terminal settings were reset to supported values."</Note> }
                            .into_any()
                    }
                }}

                <div class="mt-2 flex min-h-11 items-center justify-between px-1">
                    <Overline>"shortcuts"</Overline>
                    <Button
                        size=ButtonSize::Compact
                        variant=ButtonVariant::AccentSubtle
                        aria_pressed=shortcuts_editing
                        on_click=Callback::new(move |()| {
                            shortcuts_editing.update(|editing| *editing = !*editing);
                        })
                    >
                        {move || if shortcuts_editing.get() { "Done" } else { "Edit" }}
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
                                                    aria_label=format!("Move {label} up")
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
                                                    aria_label=format!("Move {label} down")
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
                                                    aria_label=format!("Toggle {label}")
                                                    on_click=Callback::new(move |()| {
                                                        settings.toggle_shortcut.run(id);
                                                    })
                                                />
                                            }
                                                .into_any()
                                        } else {
                                            view! {
                                                <span class="text-[10.5px] font-semibold text-faint">
                                                    {move || {
                                                        if settings
                                                            .settings
                                                            .with(|current| { current.shortcuts().is_enabled(id) })
                                                            .unwrap_or(false)
                                                        {
                                                            "Visible"
                                                        } else {
                                                            "Hidden"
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

                <Eyebrow>"scroll"</Eyebrow>
                <Card>
                    <SettingsRow
                        aria_label="Toggle scroll roller"
                        aria_pressed=Signal::derive(move || {
                            settings.settings.get().scroll_roller().is_enabled()
                        })
                        on_click=Callback::new(move |()| {
                            settings.toggle_scroll_roller.run(());
                        })
                    >
                        <FieldLabel label="Scroll roller" hint="on-screen analog scroller" />
                        <RadioIndicator active=Signal::derive(move || {
                            settings.settings.get().scroll_roller().is_enabled()
                        }) />
                    </SettingsRow>
                </Card>
            </ScreenBody>
        </Screen>
    }
}
