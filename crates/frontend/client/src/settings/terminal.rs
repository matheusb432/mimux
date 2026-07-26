use leptos::prelude::*;

use crate::{
    app::{Nav, Route},
    shared::ui::{
        AppBar, Card, Eyebrow, FieldLabel, IconButton, Note, RadioIndicator, RadioToggle,
        ScreenBody,
    },
    terminal::render::palette::colors_for,
    terminal_settings::{ShortcutMove, TerminalSettingsCtx, TerminalTheme},
};

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "Leptos settings screen keeps one reactive form boundary in a single view macro"
)]
pub fn TerminalSettings() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let settings = use_context::<TerminalSettingsCtx>().expect("TerminalSettingsCtx");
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
                on_back=Callback::new(move |()| nav.set(Route::Settings))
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
                            let (terminal_bg, terminal_text, bars) = match &colors {
                                Some(p) => {
                                    (
                                        p.background.to_string(),
                                        p.foreground.to_string(),
                                        vec![
                                            p.ansi[1].to_string(),
                                            p.ansi[2].to_string(),
                                            p.ansi[3].to_string(),
                                            p.ansi[4].to_string(),
                                            p.ansi[5].to_string(),
                                            p.ansi[6].to_string(),
                                        ],
                                    )
                                }
                                None => {
                                    (
                                        "var(--bg)".to_string(),
                                        "var(--text)".to_string(),
                                        vec!["var(--surface2)".to_string(); 6],
                                    )
                                }
                            };
                            // Default follows the live application colors instead of a fixed palette.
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
                            "−"
                        </IconButton>
                        <span aria-label="Terminal font size">{font_size}</span>
                        <IconButton
                            on_click=Callback::new(increase_font)
                            aria_label="Increase terminal font size"
                        >
                            "+"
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

                <Eyebrow>"shortcuts"</Eyebrow>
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
                                    <IconButton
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
                                        "↑"
                                    </IconButton>
                                    <IconButton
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
                                        "↓"
                                    </IconButton>
                                    <RadioToggle
                                        active=Signal::derive(move || {
                                            settings
                                                .settings
                                                .with(|current| current.shortcuts().is_enabled(id))
                                                .unwrap_or(false)
                                        })
                                        aria_label=format!("Toggle {label}")
                                        on_click=Callback::new(move |()| {
                                            settings.toggle_shortcut.run(id);
                                        })
                                    />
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
