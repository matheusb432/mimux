//! The Settings route. Currently one section — Appearance: pick a built-in
//! theme or set an accent-only custom theme. Changes apply live because the
//! theme `Effect` re-writes `:root` on every signal change, and this screen is
//! itself styled with those same variables.

use biji_ui::components::dialog;
use leptos::prelude::*;
use wire::TabProfilesConfig;

use crate::{
    app::{Nav, Route, SettingsReturn},
    shared::ui::{AppBar, Card, EmptyState, Eyebrow, FieldLabel, IconButton, Note, ScreenBody},
    tab_profiles::{TabProfilesCtx, edit},
    terminal::render::palette::colors_for,
    terminal_settings::{ShortcutMove, TerminalSettingsCtx, TerminalTheme},
    theme::{BUILTINS, CUSTOM_ID, DEFAULT_ID, ThemeCtx},
    toasts::ToastsCtx,
};

/// Seeds the color input on first use — the slate ramp's emerald-400 fallback
/// — before any custom accent value is persisted.
const SEED_ACCENT: &str = "#34d399";

/// Full literal class strings per toggle state for the `.radio` widget (a
/// hollow ring that gains an accent-filled dot when on). Tailwind's scanner
/// needs the complete utility list in source, so branches aren't built by
/// concatenation — see the Phase 4 literal-scan rule.
fn radio_class(on: bool) -> &'static str {
    if on {
        "w-5 h-5 flex-none rounded-full border-2 border-accent relative \
         after:content-[''] after:absolute after:inset-[3px] after:rounded-full after:bg-accent"
    } else {
        "w-5 h-5 flex-none rounded-full border-2 border-faint relative"
    }
}

/// Same shape as [`radio_class`] but for the tab-profile "set active" dot,
/// which additionally centers itself in a stretched row and carries its own
/// left margin.
fn pactive_class(on: bool) -> &'static str {
    if on {
        "w-5 h-5 flex-none self-center ml-3.5 rounded-full border-2 border-accent relative \
         bg-transparent cursor-pointer after:content-[''] after:absolute after:inset-[3px] \
         after:rounded-full after:bg-accent"
    } else {
        "w-5 h-5 flex-none self-center ml-3.5 rounded-full border-2 border-faint relative \
         bg-transparent cursor-pointer"
    }
}

fn toggle_expanded_profile(current: Option<&str>, selected: &str) -> Option<String> {
    (current != Some(selected)).then(|| selected.to_owned())
}

#[component]
pub fn Settings() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let settings_return = use_context::<SettingsReturn>()
        .expect("SettingsReturn ctx")
        .0;
    let theme = use_context::<ThemeCtx>().expect("ThemeCtx");

    // The active built-in id, treating first-run ("") as Slate.
    let active = move || {
        let cur = theme.name.get();
        if cur.is_empty() {
            DEFAULT_ID.to_string()
        } else {
            cur
        }
    };
    // The color input's value: persisted custom accent, or the seed default.
    let accent_value = move || {
        let a = theme.accent.get();
        if a.is_empty() {
            SEED_ACCENT.to_string()
        } else {
            a
        }
    };

    let rows = BUILTINS
        .iter()
        .map(|o| {
            let (id, label) = (o.id, o.label);
            view! {
                <button
                    class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5"
                    on:click=move |_| theme.set_name.set(id.to_string())
                >
                    // The chip carries `data-theme` so `bg-accent` (-> var(--accent))
                    // resolves to that theme's own ramp accent, not the active one.
                    <span data-theme=id class="w-4 h-4 rounded-full bg-accent"></span>
                    <FieldLabel label=label />
                    <span class=move || radio_class(active() == id)></span>
                </button>
            }
        })
        .collect_view();

    view! {
        <div class="screen">
            <AppBar
                title="Settings"
                on_back=Callback::new(move |()| nav.set(settings_return.get_untracked()))
            />
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                <Eyebrow>"appearance · theme"</Eyebrow>
                <Card>{rows}</Card>

                <Eyebrow>"custom accent"</Eyebrow>
                <Card>
                    <label class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5">
                        <span
                            class="w-[22px] h-[22px] flex-none rounded-[7px] border border-white/12"
                            style=move || format!("background:{}", accent_value())
                        ></span>
                        <FieldLabel
                            label="Accent color"
                            hint="replaces the accent on the Slate base"
                        />
                        <input
                            class="w-9 h-9 flex-none p-0 border border-line rounded-lg bg-surface2 cursor-pointer [&::-webkit-color-swatch-wrapper]:p-[3px] [&::-webkit-color-swatch]:border-0 [&::-webkit-color-swatch]:rounded-[5px]"
                            type="color"
                            prop:value=accent_value
                            on:input=move |ev| {
                                theme.set_accent.set(event_target_value(&ev));
                                theme.set_name.set(CUSTOM_ID.to_string());
                            }
                        />
                    </label>
                </Card>

                <Eyebrow>"terminal"</Eyebrow>
                <Card>
                    <button
                        class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5"
                        on:click=move |_| nav.set(Route::TerminalSettings)
                    >
                        <FieldLabel label="Terminal" hint="font size and keyboard shortcuts" />
                        <span>"›"</span>
                    </button>
                </Card>

                <Eyebrow>"tabs"</Eyebrow>
                <Card>
                    <button
                        class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5"
                        on:click=move |_| nav.set(Route::TabProfileSettings)
                    >
                        <FieldLabel label="Tab profiles" hint="fixed tabs per project group" />
                        <span>"›"</span>
                    </button>
                </Card>
                <Note>"Settings are saved on this device."</Note>
            </ScreenBody>
        </div>
    }
}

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
                            // `Default` has no registry entry (`colors_for` -> `None`);
                            // preview the live shell chrome instead of a fixed palette.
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
                                        prop:disabled=move || !can_move_up()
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
                                        prop:disabled=move || !can_move_down()
                                    >
                                        "↓"
                                    </IconButton>
                                    <button
                                        class=move || {
                                            let on = settings
                                                .settings
                                                .with(|current| current.shortcuts().is_enabled(id))
                                                .unwrap_or(false);
                                            radio_class(on)
                                        }
                                        aria-label=format!("Toggle {label}")
                                        aria-pressed=move || {
                                            settings
                                                .settings
                                                .with(|current| current.shortcuts().is_enabled(id))
                                                .unwrap_or(false)
                                                .to_string()
                                        }
                                        on:click=move |_| settings.toggle_shortcut.run(id)
                                    ></button>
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
                        <span class=move || {
                            radio_class(settings.settings.get().scroll_roller().is_enabled())
                        }></span>
                    </button>
                </Card>
            </ScreenBody>
        </div>
    }
}

/// Create/delete a profile, drop an individual tab from one, and pick the
/// active profile. Renaming is out of scope for this pass — hand-edit the
/// TOML if a profile needs a new name. Rows are controlled disclosures so one
/// profile stays expanded across config refreshes; add/delete both go through
/// a `biji_ui` dialog, which — by closing the moment the action succeeds —
/// dismisses the keyboard and returns focus to the trigger, so a just-added
/// profile can't end up hidden behind an open soft keyboard.
#[component]
pub fn TabProfileSettings() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let expanded_profile = RwSignal::new(None::<String>);

    view! {
        <div class="screen">
            <AppBar
                title="Tab profiles"
                on_back=Callback::new(move |()| nav.set(Route::Settings))
            />
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                {move || match profiles.config.get() {
                    None => view! { <EmptyState>"loading…"</EmptyState> }.into_any(),
                    Some(cfg) => {
                        let active_name = cfg.active_profile.clone();
                        let profiles_list = cfg.profiles.clone();
                        // `each` iterates a snapshot of the profile list; `cfg` itself is
                        // kept intact so `ProfileRow` can clone it again for its
                        // mutate-and-replace flows (delete profile / remove tab).
                        view! {
                            <Eyebrow>"profiles"</Eyebrow>
                            {if profiles_list.is_empty() {
                                view! {
                                    <EmptyState>"No profiles yet — add one below."</EmptyState>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <div class="settings-tgroup bg-surface border border-line rounded-lg overflow-hidden mb-1.5">
                                        {
                                            let profiles_list = profiles_list.clone();
                                            let active_name = active_name.clone();
                                            let cfg = cfg.clone();
                                            let profile_rows = profiles_list
                                                .into_iter()
                                                .enumerate()
                                                .collect::<Vec<_>>();
                                            view! {
                                                <For
                                                    each=move || profile_rows.clone()
                                                    key=|(_, profile)| profile.name.clone()
                                                    let:row
                                                >
                                                    {
                                                        let (content_index, profile) = row;
                                                        let is_active = active_name.as_deref()
                                                            == Some(profile.name.as_str());
                                                        view! {
                                                            <ProfileRow
                                                                profile=profile
                                                                is_active=is_active
                                                                cfg=cfg.clone()
                                                                expanded_profile=expanded_profile
                                                                content_index=content_index
                                                            />
                                                        }
                                                    }
                                                </For>
                                            }
                                        }
                                    </div>
                                }
                                    .into_any()
                            }}
                            <Eyebrow>"new profile"</Eyebrow>
                            <AddProfileDialog />
                            <Note>
                                "Tabs join a profile automatically once opened while it's active."
                            </Note>
                        }
                            .into_any()
                    }
                }}
            </ScreenBody>
        </div>
    }
}

/// One profile: a header row (set-active radio + controlled disclosure showing
/// the name and tab count) that expands to its tab chips and a delete-confirm
/// dialog. `cfg` is the full config as last fetched, cloned again here so
/// delete/remove-tab can mutate a fresh copy without re-reading the signal.
#[component]
fn ProfileRow(
    profile: wire::TabProfile,
    is_active: bool,
    cfg: TabProfilesConfig,
    expanded_profile: RwSignal<Option<String>>,
    content_index: usize,
) -> impl IntoView {
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let name = profile.name;
    let tabs = profile.tabs;
    let tab_count = tabs.len();
    let trigger_id = format!("tab-profile-trigger-{content_index}");
    let content_id = format!("tab-profile-content-{content_index}");

    let name_for_activate = name.clone();
    let name_for_label = name.clone();
    let name_for_tabs = name.clone();
    let name_for_expanded = name.clone();
    let name_for_toggle = name.clone();
    let name_for_content = name.clone();

    view! {
        <div class="border-b border-line last:border-b-0">
            <div class="flex items-stretch">
                <button
                    class=pactive_class(is_active)
                    aria-label=format!("Set {name_for_label} active")
                    on:click=move |_| { profiles.set_active_profile.run(name_for_activate.clone()) }
                ></button>
                // `group` lets the chevron react to this toggle's own aria-expanded.
                <button
                    id=trigger_id.clone()
                    class="group flex-1 flex items-center gap-2.5 min-w-0 text-left bg-transparent border-0 text-inherit [font:inherit] cursor-pointer py-[13px] px-3.5 focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-accent"
                    aria-controls=content_id.clone()
                    aria-expanded=move || {
                        expanded_profile
                            .with(|expanded| {
                                expanded.as_deref() == Some(name_for_expanded.as_str())
                            })
                            .to_string()
                    }
                    on:click=move |_| {
                        let current = expanded_profile.get_untracked();
                        expanded_profile
                            .set(toggle_expanded_profile(current.as_deref(), &name_for_toggle));
                    }
                >
                    <span class="flex-1 min-w-0 text-[14.5px] font-semibold truncate">
                        {name.clone()}
                    </span>
                    <span class="flex-none text-[10.5px] font-bold text-faint bg-bg border border-line rounded-full py-0.5 px-2">
                        {if tab_count == 1 {
                            "1 tab".to_string()
                        } else {
                            format!("{tab_count} tabs")
                        }}
                    </span>
                    <span class="flex-none text-faint text-xs transition-transform duration-150 group-aria-expanded:rotate-90 group-aria-expanded:text-accent">
                        "\u{203a}"
                    </span>
                </button>
            </div>
            <div
                id=content_id
                role="region"
                aria-labelledby=trigger_id
                class="pt-0.5 pr-3.5 pb-3.5 pl-11"
                class:hidden=move || {
                    expanded_profile
                        .with(|expanded| expanded.as_deref() != Some(name_for_content.as_str()))
                }
            >
                {
                    let tabs = tabs.clone();
                    let name_for_tabs = name_for_tabs.clone();
                    let cfg = cfg.clone();
                    view! {
                        {if tabs.is_empty() {
                            view! {
                                <p class="text-faint text-[11.5px] mb-2">
                                    "No tabs yet — tabs opened while this profile is active join it automatically."
                                </p>
                            }
                                .into_any()
                        } else {
                            let name_for_chips = name_for_tabs.clone();
                            let cfg_for_chips = cfg.clone();
                            let tabs_for_rows = tabs
                                .iter()
                                .enumerate()
                                .map(|(idx, tab)| { (tab.clone(), idx > 0, idx + 1 < tabs.len()) })
                                .collect::<Vec<_>>();
                            // Each `<For>` row-render closure move-captures whatever it
                            // references at construction time, so it needs its own
                            // shadow — the outer `name_for_tabs`/`cfg` stay intact for
                            // the sibling `DeleteProfileDialog` below.
                            view! {
                                <div class="flex flex-col gap-1.5 mb-2">
                                    <For
                                        each=move || tabs_for_rows.clone()
                                        key=|row| row.0.clone()
                                        let:row
                                    >
                                        {
                                            let (tab, can_move_up, can_move_down) = row;
                                            let tab_for_remove = tab.clone();
                                            let tab_for_up = tab.clone();
                                            let tab_for_down = tab.clone();
                                            let name_for_remove = name_for_chips.clone();
                                            let name_for_up = name_for_chips.clone();
                                            let name_for_down = name_for_chips.clone();
                                            let cfg_for_remove = cfg_for_chips.clone();
                                            let cfg_for_up = cfg_for_chips.clone();
                                            let cfg_for_down = cfg_for_chips.clone();
                                            view! {
                                                <div class="flex items-center gap-1.5 rounded-lg border border-line bg-bg py-1.5 pl-2.5 pr-1.5">
                                                    <span class="flex-1 min-w-0 text-[12px] font-semibold text-dim truncate">
                                                        {tab.clone()}
                                                    </span>
                                                    <button
                                                        class="grid place-items-center w-8 h-8 rounded-md border border-line bg-surface text-text text-sm cursor-pointer disabled:opacity-35 disabled:cursor-default"
                                                        aria-label=format!("Move {tab} up")
                                                        prop:disabled=!can_move_up
                                                        on:click=move |_| {
                                                            let mut next = cfg_for_up.clone();
                                                            if edit::move_tab_in_profile(
                                                                &mut next,
                                                                &name_for_up,
                                                                &tab_for_up,
                                                                edit::TabMove::Up,
                                                            ) {
                                                                profiles
                                                                    .replace
                                                                    .run((next, format!("Moved \"{tab_for_up}\"")));
                                                            }
                                                        }
                                                    >
                                                        "↑"
                                                    </button>
                                                    <button
                                                        class="grid place-items-center w-8 h-8 rounded-md border border-line bg-surface text-text text-sm cursor-pointer disabled:opacity-35 disabled:cursor-default"
                                                        aria-label=format!("Move {tab} down")
                                                        prop:disabled=!can_move_down
                                                        on:click=move |_| {
                                                            let mut next = cfg_for_down.clone();
                                                            if edit::move_tab_in_profile(
                                                                &mut next,
                                                                &name_for_down,
                                                                &tab_for_down,
                                                                edit::TabMove::Down,
                                                            ) {
                                                                profiles
                                                                    .replace
                                                                    .run((next, format!("Moved \"{tab_for_down}\"")));
                                                            }
                                                        }
                                                    >
                                                        "↓"
                                                    </button>
                                                    <button
                                                        class="grid place-items-center w-8 h-8 rounded-md border border-line bg-surface text-danger text-sm cursor-pointer hover:border-danger"
                                                        aria-label=format!("Remove {tab} from {name_for_remove}")
                                                        on:click=move |_| {
                                                            let mut next = cfg_for_remove.clone();
                                                            edit::remove_tab_from_profile(
                                                                &mut next,
                                                                &name_for_remove,
                                                                &tab_for_remove,
                                                            );
                                                            profiles
                                                                .replace
                                                                .run((next, format!("Removed \"{tab_for_remove}\"")));
                                                        }
                                                    >
                                                        "×"
                                                    </button>
                                                </div>
                                            }
                                        }
                                    </For>
                                </div>
                            }
                                .into_any()
                        }}
                        <DeleteProfileDialog
                            name=name_for_tabs.clone()
                            cfg=cfg.clone()
                            expanded_profile=expanded_profile
                        />
                    }
                }
            </div>
        </div>
    }
}

/// A "Delete profile" trigger behind a confirm dialog — deleting is
/// permanent (the profile's tab list goes with it), unlike a chip's
/// tap-to-remove, so it earns the extra step.
#[component]
fn DeleteProfileDialog(
    name: String,
    cfg: TabProfilesConfig,
    expanded_profile: RwSignal<Option<String>>,
) -> impl IntoView {
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");

    view! {
        <dialog::Root>
            {
                let name = name.clone();
                let cfg = cfg.clone();
                // dialog::Root's (and, nested below, dialog::Content's) children
                // are `ChildrenFn` — re-clone before crossing each boundary.
                view! {
                    <dialog::Trigger class="bg-transparent border border-line rounded-[7px] text-danger cursor-pointer text-[11px] font-semibold py-1.5 px-2.5 hover:border-danger">
                        "Delete profile"
                    </dialog::Trigger>
                    <dialog::Overlay class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20" />
                    <dialog::Content class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                        {
                            let name = name.clone();
                            let cfg = cfg.clone();
                            view! {
                                <div class="w-full max-w-[320px] bg-surface border border-line rounded-[14px] p-[18px] shadow-[0_20px_48px_rgba(0,0,0,0.4)]">
                                    <h3 class="text-[15px] font-bold m-0 mb-1">
                                        {format!("Delete \"{name}\"?")}
                                    </h3>
                                    <p class="text-[12.5px] text-dim m-0 mb-3.5">
                                        "Already-open tabs stay open; the pin and its tab list are gone."
                                    </p>
                                    <div class="flex gap-2 justify-end">
                                        <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                                            "Cancel"
                                        </dialog::Close>
                                        <button
                                            class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-danger border-danger text-bg2"
                                            on:click=move |_| {
                                                let mut next = cfg.clone();
                                                edit::delete_profile(&mut next, &name);
                                                if expanded_profile.get_untracked().as_deref()
                                                    == Some(name.as_str())
                                                {
                                                    expanded_profile.set(None);
                                                }
                                                profiles.replace.run((next, format!("Deleted \"{name}\"")));
                                            }
                                        >
                                            "Delete"
                                        </button>
                                    </div>
                                </div>
                            }
                        }
                    </dialog::Content>
                }
            }
        </dialog::Root>
    }
}

/// The "+ New profile" trigger and its dialog: a labeled text input, Enter or
/// "Add" submits. Closing the dialog on submit (rather than waiting for the
/// server round-trip to rebuild this screen) is what guarantees the new
/// profile is visible the instant the dialog clears — no gap where the row
/// exists but the keyboard/overlay still hides it.
#[component]
fn AddProfileDialog() -> impl IntoView {
    view! {
        <dialog::Root>
            <dialog::Trigger class="w-full bg-surface border border-dashed border-line rounded-xl text-dim cursor-pointer text-[13px] font-semibold py-[13px] px-3.5 text-center hover:text-text hover:border-accent">
                "+ New profile"
            </dialog::Trigger>
            <dialog::Overlay class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20" />
            <dialog::Content class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                <div class="w-full max-w-[320px] bg-surface border border-line rounded-[14px] p-[18px] shadow-[0_20px_48px_rgba(0,0,0,0.4)]">
                    <AddProfileForm />
                </div>
            </dialog::Content>
        </dialog::Root>
    }
}

#[component]
fn AddProfileForm() -> impl IntoView {
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let toasts = use_context::<ToastsCtx>().expect("ToastsCtx");
    let dialog = dialog::use_dialog();
    let name = RwSignal::new(String::new());

    let submit = move || {
        let mut next = profiles.config.get_untracked().unwrap_or_default();
        match edit::add_profile(&mut next, &name.get_untracked()) {
            Ok(()) => {
                let label = format!("Added \"{}\"", name.get_untracked().trim());
                profiles.replace.run((next, label));
                name.set(String::new());
                dialog.close();
            }
            Err(edit::AddProfileError::Blank) => toasts.warning("Enter a profile name"),
            Err(edit::AddProfileError::Duplicate(existing)) => {
                toasts.warning(format!("A profile named \"{existing}\" already exists"));
            }
        }
    };

    view! {
        <h3 class="text-[15px] font-bold m-0 mb-1">"New profile"</h3>
        <p class="text-[12.5px] text-dim m-0 mb-3.5">
            "Tabs join it automatically once opened while it's active."
        </p>
        <label class="block mb-4">
            <span class="block text-[10.5px] font-bold tracking-[0.06em] uppercase text-faint mb-1.5">
                "Name"
            </span>
            <input
                class="w-full bg-bg border border-line rounded-[9px] text-text text-[15px] py-[11px] px-3 focus:outline-none focus:border-accent"
                placeholder="e.g. work"
                autofocus
                prop:value=move || name.get()
                on:input=move |ev| name.set(event_target_value(&ev))
                on:keydown=move |ev| {
                    if ev.key() == "Enter" {
                        submit();
                    }
                }
            />
        </label>
        <div class="flex gap-2 justify-end">
            <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                "Cancel"
            </dialog::Close>
            <button
                class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-accent border-accent text-bg2"
                on:click=move |_| submit()
            >
                "Add"
            </button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::toggle_expanded_profile;

    #[test]
    fn selecting_a_closed_profile_expands_it() {
        assert_eq!(
            toggle_expanded_profile(None, "work"),
            Some("work".to_string())
        );
    }

    #[test]
    fn selecting_the_expanded_profile_collapses_it() {
        assert_eq!(toggle_expanded_profile(Some("work"), "work"), None);
    }

    #[test]
    fn selecting_another_profile_replaces_the_expanded_profile() {
        assert_eq!(
            toggle_expanded_profile(Some("work"), "personal"),
            Some("personal".to_string())
        );
    }
}
