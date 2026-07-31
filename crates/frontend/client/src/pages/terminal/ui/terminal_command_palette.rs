//! Fuzzy command palette for navigation, terminal input, and app actions.

use leptos::prelude::*;
use models::SessionName;

use super::super::{
    CommandPaletteVisibility, OpenTerminalSessions, TerminalNavigation, TerminalSessionActions,
    TerminalSessionState, TerminalTarget,
    terminal_model::{
        PaletteAction, PaletteEntry, PaletteGroup, PaletteNavigationTarget,
        fuzzy_palette_entry_indices,
    },
};
use crate::shared::theme::{ThemeContext, next_builtin};

/// Builds the unfiltered entry list from current application state.
fn build_command_palette_entries(open_terminals: &[SessionName]) -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    for name in open_terminals {
        entries.push(PaletteEntry {
            label: format!("session: {name}"),
            group: PaletteGroup::Sessions,
            action: PaletteAction::SwitchSession(name.clone()),
        });
    }
    for (label, bytes) in [
        ("Ctrl-R  reverse search", vec![0x12]),
        ("Ctrl-L  clear", vec![0x0c]),
        ("Ctrl-Z  suspend", vec![0x1a]),
        ("Ctrl-D  eof", vec![0x04]),
        ("pipe |", vec![b'|']),
    ] {
        entries.push(PaletteEntry {
            label: label.into(),
            group: PaletteGroup::Keys,
            action: PaletteAction::SendBytes(bytes),
        });
    }
    for (label, action) in [
        (
            "New terminal",
            PaletteAction::Navigate(PaletteNavigationTarget::TerminalPicker),
        ),
        (
            "Settings",
            PaletteAction::Navigate(PaletteNavigationTarget::Settings),
        ),
        ("Cycle theme", PaletteAction::CycleTheme),
        ("Reconnect", PaletteAction::Reconnect),
    ] {
        entries.push(PaletteEntry {
            label: label.into(),
            group: PaletteGroup::Actions,
            action,
        });
    }
    entries
}

#[component]
pub fn TerminalCommandPalette() -> impl IntoView {
    let palette_open = use_context::<CommandPaletteVisibility>()
        .expect("CommandPaletteVisibility")
        .0;
    let mounted_capabilities = use_context::<TerminalSessionState>()
        .expect("TerminalSessionState")
        .mounted_capabilities;
    let navigation = use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let session_actions =
        use_context::<TerminalSessionActions>().expect("TerminalSessionActions ctx");
    let open_terminals = use_context::<OpenTerminalSessions>()
        .expect("OpenTerminalSessions")
        .0;
    let theme = use_context::<ThemeContext>().expect("ThemeContext");
    let query = RwSignal::new(String::new());

    let cycle_theme = move || {
        theme
            .set_name
            .set(next_builtin(&theme.name.get_untracked()).to_string());
    };

    let run_action = move |action: PaletteAction| {
        palette_open.set(false);
        query.set(String::new());
        match action {
            PaletteAction::SwitchSession(name) => {
                navigation.open_terminal(TerminalTarget { name, cwd: None });
            }
            PaletteAction::SendBytes(bytes) => {
                mounted_capabilities.with_untracked(|mounted| {
                    if let Some(capabilities) = mounted.as_ref() {
                        (capabilities.send)(&bytes);
                    }
                });
            }
            PaletteAction::Navigate(PaletteNavigationTarget::TerminalPicker) => {
                navigation.open_picker();
            }
            PaletteAction::Navigate(PaletteNavigationTarget::Settings) => {
                navigation.open_settings();
            }
            PaletteAction::CycleTheme => cycle_theme(),
            PaletteAction::Reconnect => session_actions.reconnect(),
        }
    };

    let rows = move || {
        let entries = build_command_palette_entries(&open_terminals.get());
        let terminal_mounted = mounted_capabilities.with(Option::is_some);
        fuzzy_palette_entry_indices(&query.get(), &entries)
            .into_iter()
            .filter_map(|index| {
                let entry = entries[index].clone();
                // Key actions require a mounted terminal sink.
                if entry.group == PaletteGroup::Keys && !terminal_mounted {
                    return None;
                }
                let action = entry.action.clone();
                Some(view! {
                    <button
                        class="block w-full text-left bg-transparent border-0 rounded-lg \
                        text-text [font:inherit] text-sm py-3 px-2.5 cursor-pointer \
                        touch-manipulation active:bg-surface2"
                        on:click=move |_| run_action(action.clone())
                    >
                        {entry.label.clone()}
                    </button>
                })
            })
            .collect_view()
    };

    view! {
        <Show when=move || palette_open.get() fallback=|| ()>
            <div
                class="fixed inset-0 bottom-[var(--kb)] z-30 bg-[rgba(5,9,18,0.55)] \
                backdrop-blur-[2px] [-webkit-backdrop-filter:blur(2px)]"
                on:click=move |_| palette_open.set(false)
            ></div>
            <div
                class="fixed left-0 right-0 bottom-[var(--kb)] z-[31] max-h-[70dvh] flex \
                flex-col bg-surface border-t border-line rounded-t-[14px] pt-3 px-3 \
                pb-[calc(12px+env(safe-area-inset-bottom,0px))] animate-[palup_0.22s_ease-out]"
                role="dialog"
                aria-label="Command palette"
            >
                <input
                    class="w-full bg-bg border border-line rounded-[10px] text-text \
                    [font:inherit] text-base py-[11px] px-3 outline-none placeholder:text-faint"
                    placeholder="Type a session, action, or key\u{2026}"
                    autofocus
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev))
                    on:keydown=move |ev| {
                        if ev.key() == "Escape" {
                            palette_open.set(false);
                        }
                    }
                />
                <div class="flex-auto min-h-0 mt-2 overflow-auto overscroll-contain">{rows}</div>
            </div>
        </Show>
    }
}
