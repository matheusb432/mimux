use leptos::prelude::*;

use super::SettingsNavigation;
use crate::{
    entities::terminal_settings::{
        ShortcutMove, TerminalSettingsContext, TerminalTheme, colors_for,
    },
    shared::ui::{
        AppBar, Card, Eyebrow, FieldLabel, IconButton, LucideIcon, Note, RadioIndicator,
        RadioToggle, ScreenBody,
    },
};

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "Leptos settings screen keeps one reactive form boundary in a single view macro"
)]
pub fn TerminalSettingsView() -> impl IntoView {
    let navigation = use_context::<SettingsNavigation>().expect("SettingsNavigation ctx");
    let settings = use_context::<TerminalSettingsContext>().expect("TerminalSettingsContext");
    let shortcuts_editing = RwSignal::new(false);
    let font_size = move || settings.settings.get().font_size().as_px().to_string();
    let decrease_font = move |()| {
        let next = settings.settings.get_untracked().font_size().step(-1);
        settings.set_font_size.run(next);
    };
    let increase_font = move |()| settings.step_font_size.run(1);

    view! {
        <div class="screen">
            <AppBar
                title="Terminal"
                back_label="Settings"
                on_back=Callback::new(move |()| navigation.open_application())
            />
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                <Eyebrow>"theme"</Eyebrow>
                <Card role="radiogroup" aria_label="Terminal theme">
                    <For each=move || TerminalTheme::ALL.to_vec() key=|theme| theme.id() let:theme>
                        {
                            let selected = move || {
                                settings.settings.get().terminal_theme() == theme
                            };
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
                                <button
                                    class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5 items-center gap-2 min-h-11 [touch-action:manipulation] ring-inset"
                                    class:ring-2=selected
                                    class:ring-accent=selected
                                    role="radio"
                                    aria-checked=move || selected().to_string()
                                    aria-label=theme.label()
                                    on:click=move |_| settings.set_terminal_theme.run(theme)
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
                                    <span
                                        class=move || {
                                            if selected() {
                                                "ml-auto text-accent text-base leading-none"
                                            } else {
                                                "ml-auto opacity-0"
                                            }
                                        }
                                        aria-hidden="true"
                                    >
                                        "✓"
                                    </span>
                                </button>
                            }
                        }
                    </For>
                </Card>
                <Note>"applies when a terminal opens"</Note>

                <Eyebrow>"font size"</Eyebrow>
                <Card>
                    <div class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5">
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
                    </div>
                </Card>
                {move || {
                    if settings.issues.get().is_empty() {
                        ().into_any()
                    } else {
                        view! { <Note>"Terminal settings were reset to supported values."</Note> }
                            .into_any()
                    }
                }}

                <div class="mt-[9px] flex min-h-11 items-center justify-between px-1">
                    <span class="text-[9.5px] font-bold uppercase tracking-[0.12em] text-faint">
                        "shortcuts"
                    </span>
                    <button
                        type="button"
                        class="min-h-11 rounded-[10px] border-0 bg-transparent px-3 text-[11px] font-bold text-accent cursor-pointer hover:bg-surface focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                        aria-pressed=move || shortcuts_editing.get().to_string()
                        on:click=move |_| {
                            shortcuts_editing.update(|editing| *editing = !*editing);
                        }
                    >
                        {move || if shortcuts_editing.get() { "Done" } else { "Edit" }}
                    </button>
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
                                <div class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5">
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
                                </div>
                            }
                        }
                    </For>
                </Card>

                <Eyebrow>"scroll"</Eyebrow>
                <Card>
                    <button
                        class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5"
                        aria-label="Toggle scroll roller"
                        aria-pressed=move || {
                            settings.settings.get().scroll_roller().is_enabled().to_string()
                        }
                        on:click=move |_| settings.toggle_scroll_roller.run(())
                    >
                        <FieldLabel label="Scroll roller" hint="on-screen analog scroller" />
                        <RadioIndicator active=Signal::derive(move || {
                            settings.settings.get().scroll_roller().is_enabled()
                        }) />
                    </button>
                </Card>
            </ScreenBody>
        </div>
    }
}
