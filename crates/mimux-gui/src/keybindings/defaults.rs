//! Ghostty 1.4.0's default Linux bindings, from `Keybinds.init` in `src/config/Config.zig`, in its
//! order: a later binding of the same trigger replaces an earlier one, as there.

use mimux_models::ghostty::config::keybind::{
    CloseTabMode, CopyFormat, KeyModifier, KeyModifiers, KeyTrigger, KeybindAction, KeybindFlag,
    KeybindFlags, OtherKeybindAction, PhysicalKey, TriggerKey,
};

/// One default binding: its trigger, action, and flags.
pub(super) type DefaultBinding = (KeyTrigger, KeybindAction, KeybindFlags);

const NONE: KeyModifiers = KeyModifiers::EMPTY;
const SHIFT: KeyModifiers = KeyModifiers::EMPTY.with(KeyModifier::Shift);
const CTRL: KeyModifiers = KeyModifiers::EMPTY.with(KeyModifier::Ctrl);
const ALT: KeyModifiers = KeyModifiers::EMPTY.with(KeyModifier::Alt);
const CTRL_SHIFT: KeyModifiers = CTRL.with(KeyModifier::Shift);
const CTRL_ALT: KeyModifiers = CTRL.with(KeyModifier::Alt);
const CTRL_SUPER: KeyModifiers = CTRL.with(KeyModifier::Super);
const CTRL_SHIFT_ALT: KeyModifiers = CTRL_SHIFT.with(KeyModifier::Alt);
const CTRL_SHIFT_SUPER: KeyModifiers = CTRL_SHIFT.with(KeyModifier::Super);

const CONSUMED: KeybindFlags = KeybindFlags::EMPTY;
const PERFORMABLE: KeybindFlags = KeybindFlags::EMPTY.with(KeybindFlag::Performable);

fn character(modifiers: KeyModifiers, character: char) -> KeyTrigger {
    KeyTrigger {
        modifiers,
        key: TriggerKey::Unicode(character),
    }
}

fn physical(modifiers: KeyModifiers, key: PhysicalKey) -> KeyTrigger {
    KeyTrigger {
        modifiers,
        key: TriggerKey::Physical(key),
    }
}

fn other(name: &'static str, parameter: Option<&str>) -> KeybindAction {
    KeybindAction::Other(OtherKeybindAction {
        name,
        parameter: parameter.map(str::to_owned),
    })
}

/// The bindings Ghostty 1.4.0 starts with on Linux, before any `keybind` entry applies.
#[expect(
    clippy::too_many_lines,
    reason = "Ghostty's default table, kept whole and in its order"
)]
pub(super) fn default_bindings() -> Vec<DefaultBinding> {
    use KeybindAction::{
        CloseSurface, CloseTab, CopyToClipboard, DecreaseFontSize, GotoTab, IncreaseFontSize,
        LastTab, MoveTab, NewTab, NextTab, PasteFromClipboard, PasteFromSelection, PreviousTab,
        ReloadConfig, ResetFontSize, ScrollPageDown, ScrollPageUp, ScrollToBottom, ScrollToTop,
        SelectAll, ToggleCommandPalette,
    };
    use PhysicalKey::{
        ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Copy, End, Enter, Escape, F4, Home, Insert,
        PageDown, PageUp, Paste, Tab,
    };

    let mut bindings = vec![
        (character(CTRL_SHIFT, ','), ReloadConfig, CONSUMED),
        (character(CTRL, ','), other("open_config", None), CONSUMED),
        (
            physical(NONE, Copy),
            CopyToClipboard(CopyFormat::Mixed),
            CONSUMED,
        ),
        (physical(NONE, Paste), PasteFromClipboard, CONSUMED),
        (
            physical(CTRL, Insert),
            CopyToClipboard(CopyFormat::Mixed),
            CONSUMED,
        ),
        (physical(SHIFT, Insert), PasteFromClipboard, CONSUMED),
        (
            character(CTRL_SHIFT, 'c'),
            CopyToClipboard(CopyFormat::Mixed),
            PERFORMABLE,
        ),
        (character(CTRL_SHIFT, 'v'), PasteFromClipboard, PERFORMABLE),
        (character(CTRL, '='), IncreaseFontSize(1.0), CONSUMED),
        (character(CTRL, '+'), IncreaseFontSize(1.0), CONSUMED),
        (character(CTRL, '-'), DecreaseFontSize(1.0), CONSUMED),
        (character(CTRL, '0'), ResetFontSize, CONSUMED),
        (
            character(CTRL_SHIFT_SUPER, 'j'),
            other("write_screen_file", Some("copy")),
            CONSUMED,
        ),
        (
            character(CTRL_SHIFT, 'j'),
            other("write_screen_file", Some("paste")),
            CONSUMED,
        ),
        (
            character(CTRL_SHIFT_ALT, 'j'),
            other("write_screen_file", Some("open")),
            CONSUMED,
        ),
    ];
    for (key, direction) in [
        (ArrowLeft, "left"),
        (ArrowRight, "right"),
        (ArrowUp, "up"),
        (ArrowDown, "down"),
        (PageUp, "page_up"),
        (PageDown, "page_down"),
        (Home, "home"),
        (End, "end"),
    ] {
        bindings.push((
            physical(SHIFT, key),
            other("adjust_selection", Some(direction)),
            PERFORMABLE,
        ));
    }
    bindings.extend([
        (physical(CTRL_SHIFT, Tab), PreviousTab, CONSUMED),
        (physical(CTRL, Tab), NextTab, CONSUMED),
        (
            character(CTRL_SHIFT, 'n'),
            other("new_window", None),
            CONSUMED,
        ),
        (character(CTRL_SHIFT, 'w'), CloseSurface, CONSUMED),
        (character(CTRL_SHIFT, 'q'), other("quit", None), CONSUMED),
        (physical(ALT, F4), other("close_window", None), CONSUMED),
        (character(CTRL_SHIFT, 't'), NewTab, CONSUMED),
        (
            character(CTRL_SHIFT, 'w'),
            CloseTab(CloseTabMode::This),
            CONSUMED,
        ),
        (physical(CTRL_SHIFT, ArrowLeft), PreviousTab, PERFORMABLE),
        (physical(CTRL_SHIFT, ArrowRight), NextTab, PERFORMABLE),
        (physical(CTRL, PageUp), PreviousTab, PERFORMABLE),
        (physical(CTRL, PageDown), NextTab, PERFORMABLE),
        (
            character(CTRL_SHIFT, 'o'),
            other("new_split", Some("right")),
            CONSUMED,
        ),
        (
            character(CTRL_SHIFT, 'e'),
            other("new_split", Some("down")),
            CONSUMED,
        ),
        (
            character(CTRL_SUPER, '['),
            other("goto_split", Some("previous")),
            PERFORMABLE,
        ),
        (
            character(CTRL_SUPER, ']'),
            other("goto_split", Some("next")),
            PERFORMABLE,
        ),
    ]);
    for (key, direction) in [
        (ArrowUp, "up"),
        (ArrowDown, "down"),
        (ArrowLeft, "left"),
        (ArrowRight, "right"),
    ] {
        bindings.push((
            physical(CTRL_ALT, key),
            other("goto_split", Some(direction)),
            PERFORMABLE,
        ));
    }
    for (key, direction) in [
        (ArrowUp, "up,10"),
        (ArrowDown, "down,10"),
        (ArrowLeft, "left,10"),
        (ArrowRight, "right,10"),
    ] {
        bindings.push((
            physical(CTRL_SHIFT_SUPER, key),
            other("resize_split", Some(direction)),
            PERFORMABLE,
        ));
    }
    bindings.extend([
        (physical(SHIFT, Home), ScrollToTop, CONSUMED),
        (physical(SHIFT, End), ScrollToBottom, CONSUMED),
        (physical(SHIFT, PageUp), ScrollPageUp, CONSUMED),
        (physical(SHIFT, PageDown), ScrollPageDown, CONSUMED),
        (
            physical(CTRL_SHIFT, ArrowUp),
            other("jump_to_prompt", Some("-1")),
            CONSUMED,
        ),
        (
            physical(CTRL_SHIFT, ArrowDown),
            other("jump_to_prompt", Some("1")),
            CONSUMED,
        ),
        (physical(CTRL_SHIFT, PageUp), MoveTab(-1), PERFORMABLE),
        (physical(CTRL_SHIFT, PageDown), MoveTab(1), PERFORMABLE),
        (
            character(CTRL_SHIFT, 'f'),
            other("start_search", None),
            PERFORMABLE,
        ),
        (
            physical(NONE, Escape),
            other("end_search", None),
            PERFORMABLE,
        ),
        (
            character(CTRL_SHIFT, 'i'),
            other("inspector", Some("toggle")),
            CONSUMED,
        ),
        (character(CTRL_SHIFT, 'a'), SelectAll, CONSUMED),
        (physical(SHIFT, Insert), PasteFromSelection, CONSUMED),
    ]);
    let digit_keys = [
        PhysicalKey::Digit1,
        PhysicalKey::Digit2,
        PhysicalKey::Digit3,
        PhysicalKey::Digit4,
        PhysicalKey::Digit5,
        PhysicalKey::Digit6,
        PhysicalKey::Digit7,
        PhysicalKey::Digit8,
    ];
    for (position, (key, digit)) in digit_keys.into_iter().zip('1'..='8').enumerate() {
        bindings.push((physical(ALT, key), GotoTab(position + 1), PERFORMABLE));
        bindings.push((character(ALT, digit), GotoTab(position + 1), PERFORMABLE));
    }
    bindings.extend([
        (character(ALT, '9'), LastTab, PERFORMABLE),
        (
            physical(CTRL, Enter),
            other("toggle_fullscreen", None),
            CONSUMED,
        ),
        (
            physical(CTRL_SHIFT, Enter),
            other("toggle_split_zoom", None),
            CONSUMED,
        ),
        (character(CTRL_SHIFT, 'p'), ToggleCommandPalette, CONSUMED),
    ]);
    bindings
}
