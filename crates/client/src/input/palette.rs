//! Command palette: a fuzzy-searched bottom sheet over the active terminal —
//! switch sessions, run app actions, and send long-tail control sequences.

use leptos::prelude::*;

use crate::{
    app::{Nav, OpenTerms, Route, TermInput},
    input::{
        NavTarget, PaletteAction, PaletteEntry, PaletteGroup, fuzzy_filter, keybar::PaletteOpen,
    },
    theme::{ThemeCtx, next_builtin},
};

/// Build the full (unfiltered) entry list from current app state.
fn build_entries(open_terms: &[String]) -> Vec<PaletteEntry> {
    let mut es = Vec::new();
    for name in open_terms {
        es.push(PaletteEntry {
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
        es.push(PaletteEntry {
            label: label.into(),
            group: PaletteGroup::Keys,
            action: PaletteAction::SendBytes(bytes),
        });
    }
    for (label, action) in [
        (
            "New terminal",
            PaletteAction::Navigate(NavTarget::TermPicker),
        ),
        ("Settings", PaletteAction::Navigate(NavTarget::Settings)),
        ("Cycle theme", PaletteAction::CycleTheme),
        ("Reconnect", PaletteAction::Reconnect),
        ("Go to Summary", PaletteAction::Navigate(NavTarget::Agents)),
    ] {
        es.push(PaletteEntry {
            label: label.into(),
            group: PaletteGroup::Actions,
            action,
        });
    }
    es
}

#[component]
pub fn CommandPalette() -> impl IntoView {
    let open = use_context::<PaletteOpen>().expect("PaletteOpen ctx").0;
    let ti = use_context::<TermInput>().expect("TermInput ctx");
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let open_terms = use_context::<OpenTerms>().expect("OpenTerms ctx").0;
    let theme = use_context::<ThemeCtx>().expect("ThemeCtx");
    let query = RwSignal::new(String::new());

    // Advance the active built-in theme.
    let cycle_theme = move || {
        theme
            .set_name
            .set(next_builtin(&theme.name.get_untracked()).to_string());
    };

    let run = move |action: PaletteAction| {
        open.set(false);
        query.set(String::new());
        match action {
            PaletteAction::SwitchSession(name) => {
                nav.set(Route::Term { name, cwd: None });
            }
            PaletteAction::SendBytes(bytes) => {
                if let Some(f) = ti.send.get_untracked() {
                    (f)(&bytes);
                }
            }
            PaletteAction::Navigate(t) => nav.set(match t {
                NavTarget::Agents => Route::Picker,
                NavTarget::TermPicker => Route::TermPicker,
                NavTarget::Settings => Route::Settings,
            }),
            PaletteAction::CycleTheme => cycle_theme(),
            PaletteAction::Reconnect => {
                if let Route::Term { name, .. } = nav.get_untracked() {
                    nav.set(Route::Picker);
                    nav.set(Route::Term { name, cwd: None });
                }
            }
        }
    };

    let rows = move || {
        let entries = build_entries(&open_terms.get());
        let has_term = ti.send.get().is_some();
        fuzzy_filter(&query.get(), &entries)
            .into_iter()
            .filter_map(|i| {
                let e = entries[i].clone();
                // "keys" only make sense with a live terminal.
                if e.group == PaletteGroup::Keys && !has_term {
                    return None;
                }
                let action = e.action.clone();
                Some(view! {
                    <button
                        class="block w-full text-left bg-transparent border-0 rounded-lg \
                        text-text [font:inherit] text-sm py-3 px-2.5 cursor-pointer \
                        touch-manipulation active:bg-surface2"
                        on:click=move |_| run(action.clone())
                    >
                        {e.label.clone()}
                    </button>
                })
            })
            .collect_view()
    };

    view! {
        <Show when=move || open.get() fallback=|| ()>
            <div
                class="fixed inset-0 bottom-[var(--kb)] z-30 bg-[rgba(5,9,18,0.55)] \
                backdrop-blur-[2px] [-webkit-backdrop-filter:blur(2px)]"
                on:click=move |_| open.set(false)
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
                            open.set(false);
                        }
                    }
                />
                <div class="flex-auto min-h-0 mt-2 overflow-auto overscroll-contain">{rows}</div>
            </div>
        </Show>
    }
}
