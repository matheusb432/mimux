//! Terminal keybar for control keys, sticky modifiers, and command-palette access.

use leptos::prelude::*;
use leptos_use::{
    UseIntervalFnOptions, UseTimeoutFnReturn, use_interval_fn_with_options, use_timeout_fn,
    utils::Pausable,
};

use crate::{
    app::TermInput,
    input::{Key, Modifier, key_bytes},
    terminal_settings::{ShortcutId, TerminalSettingsCtx},
};

/// Hold-to-repeat timing for editing keys: one press immediately, the first
/// repeat after the delay, then one per interval until release.
const KEY_REPEAT_DELAY_MS: f64 = 400.0;
const KEY_REPEAT_INTERVAL_MS: u64 = 100;

/// Shares command-palette visibility with the keybar.
#[derive(Clone, Copy)]
pub struct PaletteOpen(pub RwSignal<bool>);

/// Requests light haptic feedback when the browser supports it.
fn haptic() {
    let Some(win) = web_sys::window() else { return };
    let nav = win.navigator();
    // Safari lacks navigator.vibrate; calling a missing shim aborts the handler.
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

/// Keybar layout utilities.
///
/// The global keyboard selector targets the `keybar` marker. Collapsing this flow child keeps the
/// terminal dock height equal to its visible content.
const KEYBAR: &str = "keybar flex items-stretch gap-1 px-2 max-h-0 opacity-0 \
    overflow-hidden pointer-events-none \
    transition-[max-height,padding,opacity] duration-[180ms] ease-out";

/// Base utilities for shortcut buttons without an active state.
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

/// A keybar key that sends on press and auto-repeats while held.
///
/// Pointer events replace `click` here: press fires on `pointerdown`, and any
/// of `pointerup`, `pointercancel` (WebKit fires it when the shortcut row
/// starts scrolling), or `pointerleave` stops the repeat.
#[component]
fn RepeatKey(label: &'static str, key: Key) -> impl IntoView {
    let ti = use_context::<TermInput>().expect("TermInput ctx");

    // The first repeat fires when the delay elapses (immediate_callback on resume),
    // then one per interval.
    let Pausable { pause, resume, .. } = use_interval_fn_with_options(
        move || send_bytes(ti, &key_bytes(key)),
        KEY_REPEAT_INTERVAL_MS,
        UseIntervalFnOptions::default()
            .immediate(false)
            .immediate_callback(true),
    );
    let UseTimeoutFnReturn { start, stop, .. } =
        use_timeout_fn(move |()| resume(), KEY_REPEAT_DELAY_MS);

    let press = move |ev: web_sys::PointerEvent| {
        // Cancelling pointerdown keeps focus on xterm's textarea (no click follows,
        // and none is handled here).
        ev.prevent_default();
        send_bytes(ti, &key_bytes(key));
        start(());
    };
    let release = move |_: web_sys::PointerEvent| {
        stop();
        pause();
    };

    view! {
        <button
            class=KEY
            tabindex="-1"
            on:pointerdown=press
            on:pointerup=release.clone()
            on:pointercancel=release.clone()
            on:pointerleave=release
        >
            {label}
        </button>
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
        ShortcutId::Backspace => {
            view! { <RepeatKey label="\u{232b}" key=Key::Backspace /> }.into_any()
        }
        ShortcutId::Left => view! { <RepeatKey label="\u{2190}" key=Key::Left /> }.into_any(),
        ShortcutId::Up => view! { <RepeatKey label="\u{2191}" key=Key::Up /> }.into_any(),
        ShortcutId::Down => view! { <RepeatKey label="\u{2193}" key=Key::Down /> }.into_any(),
        ShortcutId::Right => view! { <RepeatKey label="\u{2192}" key=Key::Right /> }.into_any(),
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
        // Prevent mousedown from blurring xterm's textarea. Cancelling pointerdown also suppresses click on WebKit.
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
