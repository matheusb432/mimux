//! Terminal keybar for control keys, sticky modifiers, and command-palette access.

use leptos::prelude::*;
use leptos_use::{
    UseIntervalFnOptions, UseTimeoutFnReturn, use_interval_fn_with_options, use_timeout_fn,
    utils::Pausable,
};
use mimux_ui_contracts::test_ids;

use super::super::{
    TerminalSessionState,
    terminal_model::{TerminalKey, TerminalModifier, apply_armed_modifier, terminal_key_bytes},
};
use crate::{
    entities::terminal_settings::{ShortcutId, TerminalSettingsContext},
    shared::ui::{Keycap, KeycapVariant},
    views::terminal::TerminalSessionsContext,
};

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

fn send_bytes(
    terminal_session_state: TerminalSessionState,
    terminal_sessions_ctx: TerminalSessionsContext,
    bytes: &[u8],
) {
    let armed_modifier = terminal_session_state.armed_modifier.get_untracked();
    let (output_bytes, next_modifier) = apply_armed_modifier(armed_modifier, bytes);
    if armed_modifier != next_modifier {
        terminal_session_state.armed_modifier.set(next_modifier);
    }
    terminal_sessions_ctx
        .with_active_capabilities_untracked(|capabilities| (capabilities.send)(&output_bytes));
    terminal_sessions_ctx.restore_keyboard_focus();
}

fn toggle_modifier(
    terminal_session_state: TerminalSessionState,
    terminal_sessions_ctx: TerminalSessionsContext,
    modifier: TerminalModifier,
) {
    terminal_session_state.armed_modifier.update(|current| {
        *current = if *current == Some(modifier) {
            None
        } else {
            Some(modifier)
        };
    });
    haptic();
    terminal_sessions_ctx.restore_keyboard_focus();
}

/// A keybar key that sends on press and auto-repeats while held.
///
/// Pointer events replace `click` here: press fires on `pointerdown`, and any
/// of `pointerup`, `pointercancel` (WebKit fires it when the shortcut row
/// starts scrolling), or `pointerleave` stops the repeat.
#[component]
fn RepeatKey(label: &'static str, key: TerminalKey) -> impl IntoView {
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();

    // The first repeat fires when the delay elapses (immediate_callback on resume),
    // then one per interval.
    let Pausable { pause, resume, .. } = use_interval_fn_with_options(
        move || {
            send_bytes(
                terminal_session_state,
                terminal_sessions_ctx,
                &terminal_key_bytes(key),
            );
        },
        KEY_REPEAT_INTERVAL_MS,
        UseIntervalFnOptions::default()
            .immediate(false)
            .immediate_callback(true),
    );
    let UseTimeoutFnReturn { start, stop, .. } =
        use_timeout_fn(move |()| resume(), KEY_REPEAT_DELAY_MS);

    let press = Callback::new(move |event: web_sys::PointerEvent| {
        // Cancelling pointerdown keeps focus on xterm's textarea (no click follows,
        // and none is handled here).
        event.prevent_default();
        send_bytes(
            terminal_session_state,
            terminal_sessions_ctx,
            &terminal_key_bytes(key),
        );
        start(());
    });
    let release = Callback::new(move |_: web_sys::PointerEvent| {
        stop();
        pause();
    });

    view! {
        <Keycap
            variant=KeycapVariant::Default
            test_id=test_ids::TERMINAL_KEY.value()
            on_pointer_down=press
            on_pointer_release=release
        >
            {label}
        </Keycap>
    }
}

#[component]
fn TerminalFixedKey(label: &'static str, key: TerminalKey) -> impl IntoView {
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();

    view! {
        <Keycap
            variant=KeycapVariant::Default
            test_id=test_ids::TERMINAL_KEY.value()
            on_click=Callback::new(move |()| {
                send_bytes(terminal_session_state, terminal_sessions_ctx, &terminal_key_bytes(key));
            })
        >
            {label}
        </Keycap>
    }
}

#[component]
fn TerminalModifierKey(label: &'static str, modifier: TerminalModifier) -> impl IntoView {
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let active =
        Signal::derive(move || terminal_session_state.armed_modifier.get() == Some(modifier));

    view! {
        <Keycap
            variant=Signal::derive(move || {
                if active.get() { KeycapVariant::Active } else { KeycapVariant::Default }
            })
            aria_pressed=active
            test_id=test_ids::TERMINAL_KEY.value()
            on_click=Callback::new(move |()| {
                toggle_modifier(terminal_session_state, terminal_sessions_ctx, modifier);
            })
        >
            {label}
        </Keycap>
    }
}

#[component]
fn TerminalInterruptKey() -> impl IntoView {
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();

    view! {
        <Keycap
            variant=KeycapVariant::Danger
            test_id=test_ids::TERMINAL_KEY.value()
            on_click=Callback::new(move |()| {
                send_bytes(terminal_session_state, terminal_sessions_ctx, &[0x03]);
                haptic();
            })
        >
            "^C"
        </Keycap>
    }
}

fn render_shortcut(shortcut_id: ShortcutId) -> AnyView {
    match shortcut_id {
        ShortcutId::Esc => {
            view! { <TerminalFixedKey label="Esc" key=TerminalKey::Esc /> }.into_any()
        }
        ShortcutId::Tab => {
            view! { <TerminalFixedKey label="Tab" key=TerminalKey::Tab /> }.into_any()
        }
        ShortcutId::Ctrl => {
            view! { <TerminalModifierKey label="Ctrl" modifier=TerminalModifier::Ctrl /> }
                .into_any()
        }
        ShortcutId::Alt => {
            view! { <TerminalModifierKey label="Alt" modifier=TerminalModifier::Alt /> }.into_any()
        }
        ShortcutId::Interrupt => view! { <TerminalInterruptKey /> }.into_any(),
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
        ShortcutId::Home => {
            view! { <TerminalFixedKey label="Home" key=TerminalKey::Home /> }.into_any()
        }
        ShortcutId::End => {
            view! { <TerminalFixedKey label="End" key=TerminalKey::End /> }.into_any()
        }
    }
}

#[component]
pub fn TerminalKeybar() -> impl IntoView {
    let terminal_settings = expect_context::<TerminalSettingsContext>();

    view! {
        // Prevent mousedown from blurring xterm's textarea before the key action runs.
        <nav
            class="flex items-stretch gap-1 overflow-hidden px-2 pb-1.5 pt-1"
            data-testid=test_ids::TERMINAL_KEYBAR.value()
            on:mousedown=|event| event.prevent_default()
        >
            <div class="flex-1 flex gap-1.5 overflow-x-auto overscroll-contain [-webkit-overflow-scrolling:touch]">
                {move || {
                    terminal_settings
                        .settings
                        .get()
                        .shortcuts()
                        .enabled()
                        .map(|slot| render_shortcut(slot.id()))
                        .collect_view()
                }}
            </div>
        </nav>
    }
}
