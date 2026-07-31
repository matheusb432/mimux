//! Terminal keybar for control keys, sticky modifiers, and command-palette access.

use leptos::prelude::*;
use leptos_use::{
    UseIntervalFnOptions, UseTimeoutFnReturn, use_interval_fn_with_options, use_timeout_fn,
    utils::Pausable,
};

use super::super::{
    TerminalSessionState,
    terminal_model::{TerminalKey, TerminalModifier, apply_armed_modifier, terminal_key_bytes},
};
use crate::entities::terminal_settings::{ShortcutId, TerminalSettingsContext};

/// Hold-to-repeat timing for editing keys: one press immediately, the first
/// repeat after the delay, then one per interval until release.
const KEY_REPEAT_DELAY_MS: f64 = 400.0;
const KEY_REPEAT_INTERVAL_MS: u64 = 100;

/// Requests light haptic feedback when the browser supports it.
fn haptic() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let navigator = window.navigator();
    // Safari lacks navigator.vibrate; calling a missing shim aborts the handler.
    let has_vibrate = js_sys::Reflect::has(
        navigator.as_ref(),
        &wasm_bindgen::JsValue::from_str("vibrate"),
    )
    .unwrap_or(false);
    if has_vibrate {
        let _ = navigator.vibrate_with_duration(10);
    }
}

fn focus_terminal(terminal_session_state: TerminalSessionState) {
    terminal_session_state
        .mounted_capabilities
        .with_untracked(|mounted| {
            if let Some(capabilities) = mounted.as_ref() {
                (capabilities.focus)();
            }
        });
}

fn send_bytes(terminal_session_state: TerminalSessionState, bytes: &[u8]) {
    let armed_modifier = terminal_session_state.armed_modifier.get_untracked();
    let (output_bytes, next_modifier) = apply_armed_modifier(armed_modifier, bytes);
    if armed_modifier != next_modifier {
        terminal_session_state.armed_modifier.set(next_modifier);
    }
    terminal_session_state
        .mounted_capabilities
        .with_untracked(|mounted| {
            if let Some(capabilities) = mounted.as_ref() {
                (capabilities.send)(&output_bytes);
                (capabilities.focus)();
            }
        });
}

fn toggle_modifier(terminal_session_state: TerminalSessionState, modifier: TerminalModifier) {
    terminal_session_state.armed_modifier.update(|current| {
        *current = if *current == Some(modifier) {
            None
        } else {
            Some(modifier)
        };
    });
    haptic();
    focus_terminal(terminal_session_state);
}

/// Terminal keybar layout utilities.
///
/// The global keyboard selector targets the `keybar` marker. Collapsing this flow child keeps the
/// terminal dock height equal to its visible content.
const TERMINAL_KEYBAR_CLASSES: &str = "keybar flex items-stretch gap-1 px-2 max-h-0 opacity-0 \
    overflow-hidden pointer-events-none \
    transition-[max-height,padding,opacity] duration-[180ms] ease-out";

/// Base utilities for shortcut buttons without an active state.
const TERMINAL_KEY_CLASSES: &str = "key flex-none min-w-[42px] h-11 px-2.5 rounded-[9px] bg-bg border \
    border-line text-text [font:inherit] text-[13px] font-semibold grid \
    place-items-center cursor-pointer touch-manipulation \
    [transition:transform_0.08s,border-color_0.12s,color_0.12s] active:scale-95";

fn terminal_key_classes(
    terminal_session_state: TerminalSessionState,
    modifier: TerminalModifier,
) -> &'static str {
    if terminal_session_state.armed_modifier.get() == Some(modifier) {
        "key armed flex-none min-w-[42px] h-11 px-2.5 rounded-[9px] bg-bg border \
        border-accent text-accent [font:inherit] text-[13px] font-semibold grid \
        place-items-center cursor-pointer touch-manipulation \
        [transition:transform_0.08s,border-color_0.12s,color_0.12s] active:scale-95 \
        shadow-[0_0_0_1px_var(--accent),0_0_8px_rgba(52,211,153,0.35)]"
    } else {
        TERMINAL_KEY_CLASSES
    }
}

/// A keybar key that sends on press and auto-repeats while held.
///
/// Pointer events replace `click` here: press fires on `pointerdown`, and any
/// of `pointerup`, `pointercancel` (WebKit fires it when the shortcut row
/// starts scrolling), or `pointerleave` stops the repeat.
#[component]
fn RepeatKey(label: &'static str, key: TerminalKey) -> impl IntoView {
    let terminal_session_state =
        use_context::<TerminalSessionState>().expect("TerminalSessionState");

    // The first repeat fires when the delay elapses (immediate_callback on resume),
    // then one per interval.
    let Pausable { pause, resume, .. } = use_interval_fn_with_options(
        move || send_bytes(terminal_session_state, &terminal_key_bytes(key)),
        KEY_REPEAT_INTERVAL_MS,
        UseIntervalFnOptions::default()
            .immediate(false)
            .immediate_callback(true),
    );
    let UseTimeoutFnReturn { start, stop, .. } =
        use_timeout_fn(move |()| resume(), KEY_REPEAT_DELAY_MS);

    let press = move |event: web_sys::PointerEvent| {
        // Cancelling pointerdown keeps focus on xterm's textarea (no click follows,
        // and none is handled here).
        event.prevent_default();
        send_bytes(terminal_session_state, &terminal_key_bytes(key));
        start(());
    };
    let release = move |_: web_sys::PointerEvent| {
        stop();
        pause();
    };

    view! {
        <button
            class=TERMINAL_KEY_CLASSES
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

fn render_shortcut(shortcut_id: ShortcutId, session_state: TerminalSessionState) -> AnyView {
    match shortcut_id {
        ShortcutId::Esc => view! {
            <button
                class=TERMINAL_KEY_CLASSES
                tabindex="-1"
                on:click=move |_| send_bytes(session_state, &terminal_key_bytes(TerminalKey::Esc))
            >
                "Esc"
            </button>
        }
        .into_any(),
        ShortcutId::Tab => view! {
            <button
                class=TERMINAL_KEY_CLASSES
                tabindex="-1"
                on:click=move |_| send_bytes(session_state, &terminal_key_bytes(TerminalKey::Tab))
            >
                "Tab"
            </button>
        }
        .into_any(),
        ShortcutId::Ctrl => view! {
            <button
                class=move || terminal_key_classes(session_state, TerminalModifier::Ctrl)
                tabindex="-1"
                on:click=move |_| toggle_modifier(session_state, TerminalModifier::Ctrl)
            >
                "Ctrl"
            </button>
        }
        .into_any(),
        ShortcutId::Alt => view! {
            <button
                class=move || terminal_key_classes(session_state, TerminalModifier::Alt)
                tabindex="-1"
                on:click=move |_| toggle_modifier(session_state, TerminalModifier::Alt)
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
                    send_bytes(session_state, &[0x03]);
                    haptic();
                }
            >
                "^C"
            </button>
        }
        .into_any(),
        ShortcutId::Backspace => {
            view! { <RepeatKey label="\u{232b}" key=TerminalKey::Backspace /> }.into_any()
        }
        ShortcutId::Left => {
            view! { <RepeatKey label="\u{2190}" key=TerminalKey::Left /> }.into_any()
        }
        ShortcutId::Up => view! { <RepeatKey label="\u{2191}" key=TerminalKey::Up /> }.into_any(),
        ShortcutId::Down => {
            view! { <RepeatKey label="\u{2193}" key=TerminalKey::Down /> }.into_any()
        }
        ShortcutId::Right => {
            view! { <RepeatKey label="\u{2192}" key=TerminalKey::Right /> }.into_any()
        }
        ShortcutId::Home => view! {
            <button
                class=TERMINAL_KEY_CLASSES
                tabindex="-1"
                on:click=move |_| send_bytes(session_state, &terminal_key_bytes(TerminalKey::Home))
            >
                "Home"
            </button>
        }
        .into_any(),
        ShortcutId::End => view! {
            <button
                class=TERMINAL_KEY_CLASSES
                tabindex="-1"
                on:click=move |_| send_bytes(session_state, &terminal_key_bytes(TerminalKey::End))
            >
                "End"
            </button>
        }
        .into_any(),
    }
}

#[component]
pub fn TerminalKeybar() -> impl IntoView {
    let terminal_session_state =
        use_context::<TerminalSessionState>().expect("TerminalSessionState");
    let terminal_settings =
        use_context::<TerminalSettingsContext>().expect("TerminalSettingsContext");

    view! {
        // Prevent mousedown from blurring xterm's textarea. Cancelling pointerdown also suppresses click on WebKit.
        <nav class=TERMINAL_KEYBAR_CLASSES on:mousedown=|event| event.prevent_default()>
            <div class="flex-1 flex gap-1.5 overflow-x-auto overscroll-contain [-webkit-overflow-scrolling:touch]">
                {move || {
                    terminal_settings
                        .settings
                        .get()
                        .shortcuts()
                        .enabled()
                        .map(|slot| render_shortcut(slot.id(), terminal_session_state))
                        .collect_view()
                }}
            </div>
        </nav>
    }
}
