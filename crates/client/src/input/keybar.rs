//! The keybar: a scrollable accessory row docked above the soft keyboard in the
//! PTY view. Emits raw bytes, arms sticky modifiers, and toggles the command
//! palette.

use leptos::prelude::*;

use crate::{
    app::TermInput,
    input::{Key, Modifier, key_bytes},
    terminal_settings::{ShortcutId, TerminalSettingsCtx},
};

/// Shared open/closed state for the command palette, toggled by the keybar.
#[derive(Clone, Copy)]
pub struct PaletteOpen(pub RwSignal<bool>);

/// Fire a light haptic where supported (best-effort, ignored otherwise).
fn haptic() {
    let Some(win) = web_sys::window() else { return };
    let nav = win.navigator();
    // Safari/iOS never implemented navigator.vibrate; calling through the
    // web-sys shim would throw and abort the rest of the event handler.
    let has_vibrate =
        js_sys::Reflect::has(nav.as_ref(), &wasm_bindgen::JsValue::from_str("vibrate"))
            .unwrap_or(false);
    if has_vibrate {
        let _ = nav.vibrate_with_duration(10);
    }
}

fn focus_terminal(ti: TermInput) {
    if let Some(f) = ti.focus.get_untracked() {
        (f)();
    }
}

fn send_bytes(ti: TermInput, bytes: &[u8]) {
    let armed = ti.armed.get_untracked();
    let (out, next) = crate::input::rewrite(armed, bytes);
    if armed != next {
        ti.armed.set(next);
    }
    if let Some(f) = ti.send.get_untracked() {
        (f)(&out);
    }
    focus_terminal(ti);
}

fn toggle_modifier(ti: TermInput, modifier: Modifier) {
    ti.armed.update(|cur| {
        *cur = if *cur == Some(modifier) {
            None
        } else {
            Some(modifier)
        };
    });
    haptic();
    focus_terminal(ti);
}

/// Utility class for the keybar `<nav>`. The keyboard-open reveal
/// (`padding`/`max-height`/`opacity` → visible) is driven by a global
/// `html[data-keyboard="open"]` attribute (`app.rs`), not a signal owned by
/// this component, so it has no clean per-element utility target — it stays
/// a raw compound-selector rule anchored on this class in `tailwind.css`,
/// same pattern as the `.screen.terminal-screen` keyboard override.
///
/// The keybar renders as a normal flow child of the dock (`terminal/mod.rs`)
/// — not its own fixed overlay — so its shown/hidden state is a real layout
/// collapse (`max-h`/padding to 0) rather than an opacity fade. That way the
/// dock's height is always exactly what's visible: no separate constant has
/// to be kept in sync with the keybar's rendered height, which is what used
/// to show as a seam between the tab strip and the keybar during the
/// keyboard open/close transition (SSH-0058).
const KEYBAR: &str = "keybar flex items-stretch gap-1 px-2 max-h-0 opacity-0 \
    overflow-hidden pointer-events-none \
    transition-[max-height,padding,opacity] duration-[180ms] ease-out";

/// Base key-button utilities, shared by every non-armed, non-fav shortcut.
const KEY: &str = "key flex-none min-w-[42px] h-11 px-2.5 rounded-[9px] bg-bg border \
    border-line text-text [font:inherit] text-[13px] font-semibold grid \
    place-items-center cursor-pointer touch-manipulation \
    [transition:transform_0.08s,border-color_0.12s,color_0.12s] active:scale-95";

fn armed_cls(ti: TermInput, modifier: Modifier) -> &'static str {
    if ti.armed.get() == Some(modifier) {
        "key armed flex-none min-w-[42px] h-11 px-2.5 rounded-[9px] bg-bg border \
        border-accent text-accent [font:inherit] text-[13px] font-semibold grid \
        place-items-center cursor-pointer touch-manipulation \
        [transition:transform_0.08s,border-color_0.12s,color_0.12s] active:scale-95 \
        shadow-[0_0_0_1px_var(--accent),0_0_8px_rgba(52,211,153,0.35)]"
    } else {
        KEY
    }
}

fn render_shortcut(id: ShortcutId, ti: TermInput) -> AnyView {
    match id {
        ShortcutId::Esc => view! {
            <button class=KEY tabindex="-1" on:click=move |_| send_bytes(ti, &key_bytes(Key::Esc))>
                "Esc"
            </button>
        }
        .into_any(),
        ShortcutId::Tab => view! {
            <button class=KEY tabindex="-1" on:click=move |_| send_bytes(ti, &key_bytes(Key::Tab))>
                "Tab"
            </button>
        }
        .into_any(),
        ShortcutId::Ctrl => view! {
            <button
                class=move || armed_cls(ti, Modifier::Ctrl)
                tabindex="-1"
                on:click=move |_| toggle_modifier(ti, Modifier::Ctrl)
            >
                "Ctrl"
            </button>
        }
        .into_any(),
        ShortcutId::Alt => view! {
            <button
                class=move || armed_cls(ti, Modifier::Alt)
                tabindex="-1"
                on:click=move |_| toggle_modifier(ti, Modifier::Alt)
            >
                "Alt"
            </button>
        }
        .into_any(),
        ShortcutId::Interrupt => view! {
            <button
                class="key flex-none min-w-[42px] h-11 px-2.5 rounded-[9px] bg-bg border \
                border-danger/40 text-danger [font:inherit] text-[13px] font-semibold grid \
                place-items-center cursor-pointer touch-manipulation \
                [transition:transform_0.08s,border-color_0.12s,color_0.12s] active:scale-95"
                tabindex="-1"
                on:click=move |_| {
                    send_bytes(ti, &[0x03]);
                    haptic();
                }
            >
                "^C"
            </button>
        }
        .into_any(),
        ShortcutId::Left => view! {
            <button class=KEY tabindex="-1" on:click=move |_| send_bytes(ti, &key_bytes(Key::Left))>
                "\u{2190}"
            </button>
        }
        .into_any(),
        ShortcutId::Up => view! {
            <button class=KEY tabindex="-1" on:click=move |_| send_bytes(ti, &key_bytes(Key::Up))>
                "\u{2191}"
            </button>
        }
        .into_any(),
        ShortcutId::Down => view! {
            <button class=KEY tabindex="-1" on:click=move |_| send_bytes(ti, &key_bytes(Key::Down))>
                "\u{2193}"
            </button>
        }
        .into_any(),
        ShortcutId::Right => view! {
            <button
                class=KEY
                tabindex="-1"
                on:click=move |_| send_bytes(ti, &key_bytes(Key::Right))
            >
                "\u{2192}"
            </button>
        }
        .into_any(),
        ShortcutId::Home => view! {
            <button class=KEY tabindex="-1" on:click=move |_| send_bytes(ti, &key_bytes(Key::Home))>
                "Home"
            </button>
        }
        .into_any(),
        ShortcutId::End => view! {
            <button class=KEY tabindex="-1" on:click=move |_| send_bytes(ti, &key_bytes(Key::End))>
                "End"
            </button>
        }
        .into_any(),
    }
}

#[component]
pub fn Keybar() -> impl IntoView {
    let ti = use_context::<TermInput>().expect("TermInput ctx");
    let terminal_settings = use_context::<TerminalSettingsCtx>().expect("TerminalSettingsCtx");

    view! {
        // Cancelling mousedown keeps taps on the bar from moving focus off
        // xterm's hidden textarea — a blur there dismisses the soft keyboard.
        // mousedown, NOT pointerdown: WebKit/iOS swallows the tap's `click`
        // when pointerdown is cancelled (Chromium keeps it, per spec), while
        // cancelling the compat mousedown blocks only its focus-change default
        // in both engines.
        <nav class=KEYBAR on:mousedown=|ev| ev.prevent_default()>
            <div class="flex-1 flex gap-1.5 overflow-x-auto overscroll-contain [-webkit-overflow-scrolling:touch]">
                {move || {
                    terminal_settings
                        .settings
                        .get()
                        .shortcuts()
                        .enabled()
                        .map(|slot| render_shortcut(slot.id(), ti))
                        .collect_view()
                }}
            </div>
        </nav>
    }
}
