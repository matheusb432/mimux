//! Ghostty's `keybind` grammar: `[table/][prefix:]…trigger[>trigger…]=action[:parameter]`.

use mimux_models::ghostty::config::keybind::{
    CloseTabMode, CopyFormat, KeyModifier, KeyModifiers, KeyTableName, KeyTrigger, Keybind,
    KeybindAction, KeybindDirective, KeybindFlag, KeybindFlags, OtherKeybindAction, PhysicalKey,
    TriggerKey,
};

use super::{
    number::{Radix, parse_integer},
    zig_string,
};

/// Decodes a non-empty `keybind` value; the caller resets bindings for an empty one.
pub(super) fn decode(value: &str) -> Result<KeybindDirective, String> {
    if value == "clear" {
        return Ok(KeybindDirective::Clear);
    }
    let assignment = value.find('=').unwrap_or(value.len());
    if let Some(slash) = value[..assignment].find('/') {
        let table = &value[..slash];
        if !table.is_empty() && !table.contains(['+', '>']) {
            return decode_in_table(table, &value[slash + 1..]);
        }
    }
    Ok(match decode_binding(value)? {
        Binding::Bind(keybind) => KeybindDirective::Bind(keybind),
        Binding::Chain(action) => KeybindDirective::Chain(action),
    })
}

fn decode_in_table(table: &str, binding: &str) -> Result<KeybindDirective, String> {
    let table = KeyTableName::try_new(table.to_owned()).map_err(|error| error.to_string())?;
    if binding.is_empty() {
        return Ok(KeybindDirective::ResetTable(table));
    }
    match decode_binding(binding)? {
        Binding::Bind(keybind) => Ok(KeybindDirective::BindInTable { table, keybind }),
        Binding::Chain(_) => Err("chained actions belong to the root table".to_owned()),
    }
}

enum Binding {
    Bind(Keybind),
    Chain(KeybindAction),
}

fn decode_binding(input: &str) -> Result<Binding, String> {
    let (flags, input) = decode_flags(input)?;
    let assignment = find_assignment(input).ok_or("a keybind needs `trigger=action`")?;
    let action = decode_action(&input[assignment + 1..])?;
    let triggers = &input[..assignment];
    if triggers == "chain" {
        if flags != KeybindFlags::EMPTY {
            return Err("chained actions cannot have prefixes".to_owned());
        }
        return Ok(Binding::Chain(action));
    }
    let sequence = triggers
        .split('>')
        .map(decode_trigger)
        .collect::<Result<Vec<_>, _>>()?;
    Keybind::try_new(flags, sequence, action)
        .map(Binding::Bind)
        .map_err(|error| error.to_string())
}

fn decode_flags(mut input: &str) -> Result<(KeybindFlags, &str), String> {
    let mut flags = KeybindFlags::EMPTY;
    while let Some((prefix, rest)) = input.split_once(':') {
        let flag = match prefix {
            "all" => KeybindFlag::All,
            "global" => KeybindFlag::Global,
            "unconsumed" => KeybindFlag::Unconsumed,
            "performable" => KeybindFlag::Performable,
            _ => break,
        };
        if !flags.insert(flag) {
            return Err(format!("the `{prefix}:` prefix repeats"));
        }
        input = rest;
    }
    Ok((flags, input))
}

/// The `=` separating triggers from the action; `=` before `+` or `=` names the equals key.
fn find_assignment(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut offset = 0;
    loop {
        let index = offset + input[offset..].find('=')?;
        if matches!(bytes.get(index + 1), Some(b'+' | b'=')) {
            offset = index + 1;
            continue;
        }
        return Some(index);
    }
}

fn decode_trigger(input: &str) -> Result<KeyTrigger, String> {
    if input.is_empty() {
        return Err("a trigger is empty".to_owned());
    }
    let mut modifiers = KeyModifiers::EMPTY;
    let mut key = None;
    let mut rest = input;
    while !rest.is_empty() {
        let (part, remainder) = rest.split_once('+').unwrap_or((rest, ""));
        rest = remainder;
        if let Some(modifier) = decode_modifier(part) {
            if !modifiers.insert(modifier) {
                return Err(format!("the `{part}` modifier repeats in `{input}`"));
            }
            continue;
        }
        if key.is_some() {
            return Err(format!("`{input}` names more than one key"));
        }
        key = Some(decode_key(part).ok_or_else(|| format!("`{part}` is not a key"))?);
    }
    let key = key.ok_or_else(|| format!("`{input}` names no key"))?;
    Ok(KeyTrigger { modifiers, key })
}

fn decode_modifier(name: &str) -> Option<KeyModifier> {
    Some(match name {
        "shift" => KeyModifier::Shift,
        "ctrl" | "control" => KeyModifier::Ctrl,
        "alt" | "opt" | "option" => KeyModifier::Alt,
        "super" | "cmd" | "command" => KeyModifier::Super,
        "caps_lock" => KeyModifier::CapsLock,
        "num_lock" => KeyModifier::NumLock,
        _ => return None,
    })
}

/// Ghostty's order: snake-case names, one character, W3C codes, `catch_all`, then 1.1 names.
fn decode_key(part: &str) -> Option<TriggerKey> {
    if part.is_empty() {
        return Some(TriggerKey::Unicode('+'));
    }
    if let Some(key) = PhysicalKey::from_name(part) {
        return Some(TriggerKey::Physical(key));
    }
    let mut characters = part.chars();
    if let (Some(character), None) = (characters.next(), characters.next()) {
        return Some(TriggerKey::Unicode(character));
    }
    if let Some(key) = physical_key_from_w3c(part) {
        return Some(TriggerKey::Physical(key));
    }
    if part == "catch_all" {
        return Some(TriggerKey::CatchAll);
    }
    let legacy = part.strip_prefix("physical:");
    let name = legacy.unwrap_or(part);
    let key = LEGACY_KEYS
        .iter()
        .find_map(|(legacy_name, key)| (*legacy_name == name).then_some(*key))?;
    match (legacy, key) {
        (_, LegacyKey::Physical(key)) | (Some(_), LegacyKey::Character(_, Some(key))) => {
            Some(TriggerKey::Physical(key))
        }
        (Some(_), LegacyKey::Character(_, None)) => None,
        (None, LegacyKey::Character(character, _)) => Some(TriggerKey::Unicode(character)),
    }
}

/// Converts `KeyA`, `Digit1`, or `ArrowUp` to `key_a`, `digit_1`, or `arrow_up`.
fn physical_key_from_w3c(code: &str) -> Option<PhysicalKey> {
    if let Some(key) = PhysicalKey::from_name(&code.to_ascii_lowercase()) {
        return Some(key);
    }
    let mut name = String::with_capacity(code.len() * 2);
    for (index, character) in code.chars().enumerate() {
        match character {
            'a'..='z' => name.push(character),
            'A'..='Z' | '0'..='9' => {
                if index > 0 {
                    name.push('_');
                }
                name.push(character.to_ascii_lowercase());
            }
            _ => return None,
        }
    }
    PhysicalKey::from_name(&name)
}

#[derive(Clone, Copy)]
enum LegacyKey {
    Physical(PhysicalKey),
    /// A character binding and the key its `physical:` form names, if any.
    Character(char, Option<PhysicalKey>),
}

/// Ghostty 1.1 key names that 1.4.0 still accepts.
const LEGACY_KEYS: &[(&str, LegacyKey)] = &[
    ("zero", LegacyKey::Character('0', Some(PhysicalKey::Digit0))),
    ("one", LegacyKey::Character('1', Some(PhysicalKey::Digit1))),
    ("two", LegacyKey::Character('2', Some(PhysicalKey::Digit2))),
    (
        "three",
        LegacyKey::Character('3', Some(PhysicalKey::Digit3)),
    ),
    ("four", LegacyKey::Character('4', Some(PhysicalKey::Digit4))),
    ("five", LegacyKey::Character('5', Some(PhysicalKey::Digit5))),
    ("six", LegacyKey::Character('6', Some(PhysicalKey::Digit6))),
    (
        "seven",
        LegacyKey::Character('7', Some(PhysicalKey::Digit7)),
    ),
    (
        "eight",
        LegacyKey::Character('8', Some(PhysicalKey::Digit8)),
    ),
    ("nine", LegacyKey::Character('9', Some(PhysicalKey::Digit9))),
    ("plus", LegacyKey::Character('+', None)),
    (
        "apostrophe",
        LegacyKey::Character('\'', Some(PhysicalKey::Quote)),
    ),
    ("grave_accent", LegacyKey::Physical(PhysicalKey::Backquote)),
    (
        "left_bracket",
        LegacyKey::Physical(PhysicalKey::BracketLeft),
    ),
    (
        "right_bracket",
        LegacyKey::Physical(PhysicalKey::BracketRight),
    ),
    ("up", LegacyKey::Physical(PhysicalKey::ArrowUp)),
    ("down", LegacyKey::Physical(PhysicalKey::ArrowDown)),
    ("left", LegacyKey::Physical(PhysicalKey::ArrowLeft)),
    ("right", LegacyKey::Physical(PhysicalKey::ArrowRight)),
    ("kp_0", LegacyKey::Physical(PhysicalKey::Numpad0)),
    ("kp_1", LegacyKey::Physical(PhysicalKey::Numpad1)),
    ("kp_2", LegacyKey::Physical(PhysicalKey::Numpad2)),
    ("kp_3", LegacyKey::Physical(PhysicalKey::Numpad3)),
    ("kp_4", LegacyKey::Physical(PhysicalKey::Numpad4)),
    ("kp_5", LegacyKey::Physical(PhysicalKey::Numpad5)),
    ("kp_6", LegacyKey::Physical(PhysicalKey::Numpad6)),
    ("kp_7", LegacyKey::Physical(PhysicalKey::Numpad7)),
    ("kp_8", LegacyKey::Physical(PhysicalKey::Numpad8)),
    ("kp_9", LegacyKey::Physical(PhysicalKey::Numpad9)),
    ("kp_add", LegacyKey::Physical(PhysicalKey::NumpadAdd)),
    (
        "kp_subtract",
        LegacyKey::Physical(PhysicalKey::NumpadSubtract),
    ),
    (
        "kp_multiply",
        LegacyKey::Physical(PhysicalKey::NumpadMultiply),
    ),
    ("kp_divide", LegacyKey::Physical(PhysicalKey::NumpadDivide)),
    (
        "kp_decimal",
        LegacyKey::Physical(PhysicalKey::NumpadDecimal),
    ),
    ("kp_enter", LegacyKey::Physical(PhysicalKey::NumpadEnter)),
    ("kp_equal", LegacyKey::Physical(PhysicalKey::NumpadEqual)),
    (
        "kp_separator",
        LegacyKey::Physical(PhysicalKey::NumpadSeparator),
    ),
    ("kp_left", LegacyKey::Physical(PhysicalKey::NumpadLeft)),
    ("kp_right", LegacyKey::Physical(PhysicalKey::NumpadRight)),
    ("kp_up", LegacyKey::Physical(PhysicalKey::NumpadUp)),
    ("kp_down", LegacyKey::Physical(PhysicalKey::NumpadDown)),
    ("kp_page_up", LegacyKey::Physical(PhysicalKey::NumpadPageUp)),
    (
        "kp_page_down",
        LegacyKey::Physical(PhysicalKey::NumpadPageDown),
    ),
    ("kp_home", LegacyKey::Physical(PhysicalKey::NumpadHome)),
    ("kp_end", LegacyKey::Physical(PhysicalKey::NumpadEnd)),
    ("kp_insert", LegacyKey::Physical(PhysicalKey::NumpadInsert)),
    ("kp_delete", LegacyKey::Physical(PhysicalKey::NumpadDelete)),
    ("kp_begin", LegacyKey::Physical(PhysicalKey::NumpadBegin)),
    ("left_shift", LegacyKey::Physical(PhysicalKey::ShiftLeft)),
    ("right_shift", LegacyKey::Physical(PhysicalKey::ShiftRight)),
    (
        "left_control",
        LegacyKey::Physical(PhysicalKey::ControlLeft),
    ),
    (
        "right_control",
        LegacyKey::Physical(PhysicalKey::ControlRight),
    ),
    ("left_alt", LegacyKey::Physical(PhysicalKey::AltLeft)),
    ("right_alt", LegacyKey::Physical(PhysicalKey::AltRight)),
    ("left_super", LegacyKey::Physical(PhysicalKey::MetaLeft)),
    ("right_super", LegacyKey::Physical(PhysicalKey::MetaRight)),
];

fn decode_action(input: &str) -> Result<KeybindAction, String> {
    let (name, parameter) = match input.split_once(':') {
        Some((name, parameter)) => (name, Some(parameter)),
        None => (input, None),
    };
    if name.is_empty() {
        return Err("a keybind needs an action".to_owned());
    }
    let action = Action { name, parameter };
    Ok(match name {
        "ignore" => action.bare(KeybindAction::Ignore)?,
        "unbind" => action.bare(KeybindAction::Unbind)?,
        "csi" => KeybindAction::Csi(action.required()?.to_owned()),
        "esc" => KeybindAction::Esc(action.required()?.to_owned()),
        "text" => KeybindAction::Text(
            zig_string::decode(action.required()?)
                .ok_or("`text:` holds a malformed escape sequence")?,
        ),
        "copy_to_clipboard" => KeybindAction::CopyToClipboard(action.choice(&[
            ("plain", CopyFormat::Plain),
            ("vt", CopyFormat::Vt),
            ("html", CopyFormat::Html),
            ("mixed", CopyFormat::Mixed),
        ])?),
        "paste_from_clipboard" => action.bare(KeybindAction::PasteFromClipboard)?,
        "paste_from_selection" => action.bare(KeybindAction::PasteFromSelection)?,
        "increase_font_size" => KeybindAction::IncreaseFontSize(action.float()?),
        "decrease_font_size" => KeybindAction::DecreaseFontSize(action.float()?),
        "reset_font_size" => action.bare(KeybindAction::ResetFontSize)?,
        "set_font_size" => KeybindAction::SetFontSize(action.float()?),
        "new_tab" => action.bare(KeybindAction::NewTab)?,
        "previous_tab" => action.bare(KeybindAction::PreviousTab)?,
        "next_tab" => action.bare(KeybindAction::NextTab)?,
        "last_tab" => action.bare(KeybindAction::LastTab)?,
        "goto_tab" => KeybindAction::GotoTab(action.integer()?),
        "move_tab" => KeybindAction::MoveTab(action.integer()?),
        "close_tab" => KeybindAction::CloseTab(action.choice(&[
            ("this", CloseTabMode::This),
            ("other", CloseTabMode::Other),
            ("right", CloseTabMode::Right),
        ])?),
        "close_surface" => action.bare(KeybindAction::CloseSurface)?,
        "reload_config" => action.bare(KeybindAction::ReloadConfig)?,
        "toggle_command_palette" => action.bare(KeybindAction::ToggleCommandPalette)?,
        "select_all" => action.bare(KeybindAction::SelectAll)?,
        "clear_screen" => action.bare(KeybindAction::ClearScreen)?,
        "scroll_to_top" => action.bare(KeybindAction::ScrollToTop)?,
        "scroll_to_bottom" => action.bare(KeybindAction::ScrollToBottom)?,
        "scroll_page_up" => action.bare(KeybindAction::ScrollPageUp)?,
        "scroll_page_down" => action.bare(KeybindAction::ScrollPageDown)?,
        "scroll_page_lines" => KeybindAction::ScrollPageLines(action.integer()?),
        "activate_key_table" => KeybindAction::ActivateKeyTable(action.table()?),
        "activate_key_table_once" => KeybindAction::ActivateKeyTableOnce(action.table()?),
        "deactivate_key_table" => action.bare(KeybindAction::DeactivateKeyTable)?,
        "deactivate_all_key_tables" => action.bare(KeybindAction::DeactivateAllKeyTables)?,
        "end_key_sequence" => action.bare(KeybindAction::EndKeySequence)?,
        "cursor_key" => return Err("`cursor_key` cannot be bound".to_owned()),
        _ => action.other()?,
    })
}

struct Action<'a> {
    name: &'a str,
    parameter: Option<&'a str>,
}

impl<'a> Action<'a> {
    fn bare(&self, action: KeybindAction) -> Result<KeybindAction, String> {
        match self.parameter {
            None => Ok(action),
            Some(_) => Err(format!("`{}` takes no parameter", self.name)),
        }
    }

    fn required(&self) -> Result<&'a str, String> {
        self.parameter
            .ok_or_else(|| format!("`{}` needs a parameter after `:`", self.name))
    }

    fn choice<T: Copy + Default>(&self, choices: &[(&str, T)]) -> Result<T, String> {
        let Some(parameter) = self.parameter else {
            return Ok(T::default());
        };
        choices
            .iter()
            .find_map(|(name, value)| (*name == parameter).then_some(*value))
            .ok_or_else(|| format!("`{}` does not accept `{parameter}`", self.name))
    }

    fn integer<T: TryFrom<i128>>(&self) -> Result<T, String> {
        let parameter = self.required()?;
        parse_integer(parameter, Radix::Decimal)
            .ok_or_else(|| format!("`{}` needs an integer, not `{parameter}`", self.name))
    }

    /// A finite number: Rust's parser also accepts `nan` and `inf`, which no font size means.
    fn float(&self) -> Result<f32, String> {
        let parameter = self.required()?;
        parameter
            .parse()
            .ok()
            .filter(|value: &f32| value.is_finite())
            .ok_or_else(|| format!("`{}` needs a number, not `{parameter}`", self.name))
    }

    fn table(&self) -> Result<KeyTableName, String> {
        KeyTableName::try_new(self.required()?.to_owned()).map_err(|error| error.to_string())
    }

    fn other(&self) -> Result<KeybindAction, String> {
        let (name, parameter) = OTHER_ACTIONS
            .iter()
            .find(|(name, _)| *name == self.name)
            .ok_or_else(|| format!("`{}` is not a Ghostty action", self.name))?;
        match (parameter, self.parameter) {
            (Parameter::None, Some(_)) => return Err(format!("`{name}` takes no parameter")),
            (Parameter::Required, None) => {
                return Err(format!("`{name}` needs a parameter after `:`"));
            }
            _ => {}
        }
        Ok(KeybindAction::Other(OtherKeybindAction {
            name,
            parameter: self.parameter.map(str::to_owned),
        }))
    }
}

enum Parameter {
    None,
    Optional,
    Required,
}

/// Ghostty 1.4.0 actions without a [`KeybindAction`] variant.
const OTHER_ACTIONS: &[(&str, Parameter)] = &[
    ("reset", Parameter::None),
    ("copy_url_to_clipboard", Parameter::None),
    ("copy_title_to_clipboard", Parameter::None),
    ("search", Parameter::Required),
    ("search_selection", Parameter::None),
    ("navigate_search", Parameter::Required),
    ("start_search", Parameter::None),
    ("end_search", Parameter::None),
    ("scroll_to_selection", Parameter::None),
    ("scroll_to_row", Parameter::Required),
    ("scroll_page_fractional", Parameter::Required),
    ("adjust_selection", Parameter::Required),
    ("jump_to_prompt", Parameter::Required),
    ("write_scrollback_file", Parameter::Required),
    ("write_screen_file", Parameter::Required),
    ("write_selection_file", Parameter::Required),
    ("new_window", Parameter::None),
    ("move_tab_to_new_window", Parameter::None),
    ("toggle_tab_overview", Parameter::None),
    ("prompt_surface_title", Parameter::None),
    ("prompt_tab_title", Parameter::None),
    ("prompt_window_title", Parameter::None),
    ("set_surface_title", Parameter::Required),
    ("set_tab_title", Parameter::Required),
    ("set_window_title", Parameter::Required),
    ("new_split", Parameter::Optional),
    ("goto_split", Parameter::Required),
    ("goto_window", Parameter::Required),
    ("toggle_split_zoom", Parameter::None),
    ("toggle_readonly", Parameter::None),
    ("resize_split", Parameter::Required),
    ("equalize_splits", Parameter::None),
    ("reset_window_size", Parameter::None),
    ("inspector", Parameter::Required),
    ("show_gtk_inspector", Parameter::None),
    ("show_on_screen_keyboard", Parameter::None),
    ("open_config", Parameter::Optional),
    ("close_window", Parameter::None),
    ("close_all_windows", Parameter::None),
    ("toggle_maximize", Parameter::None),
    ("toggle_fullscreen", Parameter::None),
    ("toggle_window_decorations", Parameter::None),
    ("toggle_window_float_on_top", Parameter::None),
    ("toggle_secure_input", Parameter::None),
    ("toggle_mouse_reporting", Parameter::None),
    ("toggle_quick_terminal", Parameter::None),
    ("toggle_visibility", Parameter::None),
    ("toggle_background_opacity", Parameter::None),
    ("check_for_updates", Parameter::None),
    ("undo", Parameter::None),
    ("redo", Parameter::None),
    ("quit", Parameter::None),
    ("crash", Parameter::Required),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger(modifiers: KeyModifiers, key: TriggerKey) -> KeyTrigger {
        KeyTrigger { modifiers, key }
    }

    fn ctrl() -> KeyModifiers {
        KeyModifiers::EMPTY.with(KeyModifier::Ctrl)
    }

    fn bind(value: &str) -> Result<Keybind, String> {
        match decode(value)? {
            KeybindDirective::Bind(keybind) => Ok(keybind),
            other => Err(format!("`{value}` decoded to {other:?}")),
        }
    }

    #[test]
    fn triggers_decode_modifiers_aliases_and_every_key_form() {
        let shift_super = KeyModifiers::EMPTY
            .with(KeyModifier::Shift)
            .with(KeyModifier::Super);
        let alt = KeyModifiers::EMPTY.with(KeyModifier::Alt);
        let none = KeyModifiers::EMPTY;
        for (input, expected) in [
            ("ctrl+a", trigger(ctrl(), TriggerKey::Unicode('a'))),
            ("control+A", trigger(ctrl(), TriggerKey::Unicode('A'))),
            ("a+ctrl", trigger(ctrl(), TriggerKey::Unicode('a'))),
            (
                "shift+cmd+t",
                trigger(shift_super, TriggerKey::Unicode('t')),
            ),
            ("opt+é", trigger(alt, TriggerKey::Unicode('é'))),
            (
                "option+key_a",
                trigger(alt, TriggerKey::Physical(PhysicalKey::KeyA)),
            ),
            (
                "KeyA",
                trigger(none, TriggerKey::Physical(PhysicalKey::KeyA)),
            ),
            (
                "Digit1",
                trigger(none, TriggerKey::Physical(PhysicalKey::Digit1)),
            ),
            (
                "ArrowUp",
                trigger(none, TriggerKey::Physical(PhysicalKey::ArrowUp)),
            ),
            ("F12", trigger(none, TriggerKey::Physical(PhysicalKey::F12))),
            (
                "Escape",
                trigger(none, TriggerKey::Physical(PhysicalKey::Escape)),
            ),
            (
                "page_up",
                trigger(none, TriggerKey::Physical(PhysicalKey::PageUp)),
            ),
            (
                "up",
                trigger(none, TriggerKey::Physical(PhysicalKey::ArrowUp)),
            ),
            ("plus", trigger(none, TriggerKey::Unicode('+'))),
            (
                "physical:one",
                trigger(none, TriggerKey::Physical(PhysicalKey::Digit1)),
            ),
            (
                "kp_enter",
                trigger(none, TriggerKey::Physical(PhysicalKey::NumpadEnter)),
            ),
            ("ctrl++", trigger(ctrl(), TriggerKey::Unicode('+'))),
            ("ctrl+catch_all", trigger(ctrl(), TriggerKey::CatchAll)),
            (
                "caps_lock+num_lock+x",
                trigger(
                    KeyModifiers::EMPTY
                        .with(KeyModifier::CapsLock)
                        .with(KeyModifier::NumLock),
                    TriggerKey::Unicode('x'),
                ),
            ),
        ] {
            assert_eq!(decode_trigger(input), Ok(expected), "{input}");
        }
        for input in [
            "",
            "ctrl+ctrl+a",
            "ctrl+control+a",
            "ctrl+a+b",
            "ctrl",
            "hyper+a",
            "physical:a",
            "physical:plus",
        ] {
            assert!(decode_trigger(input).is_err(), "{input}");
        }
    }

    #[test]
    fn bindings_split_prefixes_sequences_and_the_assignment() -> Result<(), String> {
        let keybind = bind("global:unconsumed:ctrl+grave_accent=toggle_quick_terminal")?;
        assert_eq!(
            keybind.flags(),
            KeybindFlags::EMPTY
                .with(KeybindFlag::Global)
                .with(KeybindFlag::Unconsumed)
        );
        assert_eq!(
            keybind.action(),
            &KeybindAction::Other(OtherKeybindAction {
                name: "toggle_quick_terminal",
                parameter: None,
            })
        );

        let keybind = bind("performable:all:ctrl+c=copy_to_clipboard")?;
        assert_eq!(
            keybind.flags(),
            KeybindFlags::EMPTY
                .with(KeybindFlag::Performable)
                .with(KeybindFlag::All)
        );
        assert_eq!(
            keybind.action(),
            &KeybindAction::CopyToClipboard(CopyFormat::Mixed)
        );

        let keybind = bind("ctrl+a>n=new_tab")?;
        assert_eq!(
            keybind.sequence(),
            [
                trigger(ctrl(), TriggerKey::Unicode('a')),
                trigger(KeyModifiers::EMPTY, TriggerKey::Unicode('n')),
            ]
        );

        let keybind = bind("ctrl+==increase_font_size:1")?;
        assert_eq!(
            keybind.sequence(),
            [trigger(ctrl(), TriggerKey::Unicode('='))]
        );
        assert_eq!(keybind.action(), &KeybindAction::IncreaseFontSize(1.0));

        let keybind = bind("=+ctrl=text:=")?;
        assert_eq!(
            keybind.sequence(),
            [trigger(ctrl(), TriggerKey::Unicode('='))]
        );
        assert_eq!(keybind.action(), &KeybindAction::Text(b"=".to_vec()));

        assert_eq!(
            bind("ctrl+/=text:/")?.sequence(),
            [trigger(ctrl(), TriggerKey::Unicode('/'))]
        );
        assert_eq!(
            bind("/=ignore")?.sequence(),
            [trigger(KeyModifiers::EMPTY, TriggerKey::Unicode('/'))]
        );
        Ok(())
    }

    #[test]
    fn directives_cover_clear_tables_and_chains() -> Result<(), String> {
        let table = || KeyTableName::try_new("vim".to_owned()).unwrap();
        assert_eq!(decode("clear"), Ok(KeybindDirective::Clear));
        assert_eq!(decode("vim/"), Ok(KeybindDirective::ResetTable(table())));
        let KeybindDirective::BindInTable {
            table: name,
            keybind,
        } = decode("vim/global:j=scroll_page_lines:-1")?
        else {
            return Err("table binding did not decode".to_owned());
        };
        assert_eq!(name, table());
        assert!(keybind.flags().contains(KeybindFlag::Global));
        assert_eq!(keybind.action(), &KeybindAction::ScrollPageLines(-1));
        assert_eq!(
            decode("chain=goto_tab:2"),
            Ok(KeybindDirective::Chain(KeybindAction::GotoTab(2)))
        );
        for value in [
            "vim/chain=new_tab",
            "global:chain=new_tab",
            "global:ctrl+a>b=new_tab",
            "all:all:a=new_tab",
            "unconsumed:unconsumed:a=new_tab",
            "ctrl+a",
            "ctrl+a=",
            "a>=new_tab",
            "a=no_such_action",
            "a=new_tab:1",
            "a=goto_tab",
            "a=goto_tab:x",
            "a=goto_tab:-1",
            "a=text:\\q",
            "a=cursor_key:x",
            "a=new_window:now",
            "a=goto_split",
            "a=move_tab_to_new_window:1",
            "a=prompt_window_title:logs",
            "a=set_window_title",
            "a=copy_to_clipboard:rtf",
            "a=set_font_size:nan",
            "a=increase_font_size:inf",
            "a=decrease_font_size:-infinity",
        ] {
            assert!(decode(value).is_err(), "{value}");
        }
        Ok(())
    }

    #[test]
    fn actions_decode_parameters_raw_or_escaped() {
        for (input, expected) in [
            ("ignore", KeybindAction::Ignore),
            ("unbind", KeybindAction::Unbind),
            ("csi:A B", KeybindAction::Csi("A B".to_owned())),
            ("esc:d", KeybindAction::Esc("d".to_owned())),
            (
                r"text:\x1b:wq\n",
                KeybindAction::Text(b"\x1b:wq\n".to_vec()),
            ),
            (r"text:\xe9", KeybindAction::Text(vec![0xe9])),
            ("text:é", KeybindAction::Text("é".as_bytes().to_vec())),
            ("text:", KeybindAction::Text(Vec::new())),
            ("goto_tab:3", KeybindAction::GotoTab(3)),
            ("move_tab:-1", KeybindAction::MoveTab(-1)),
            ("close_tab", KeybindAction::CloseTab(CloseTabMode::This)),
            (
                "close_tab:right",
                KeybindAction::CloseTab(CloseTabMode::Right),
            ),
            (
                "copy_to_clipboard:plain",
                KeybindAction::CopyToClipboard(CopyFormat::Plain),
            ),
            ("set_font_size:13.5", KeybindAction::SetFontSize(13.5)),
            (
                "activate_key_table_once:vim",
                KeybindAction::ActivateKeyTableOnce(
                    KeyTableName::try_new("vim".to_owned()).unwrap(),
                ),
            ),
            (
                "new_split",
                KeybindAction::Other(OtherKeybindAction {
                    name: "new_split",
                    parameter: None,
                }),
            ),
            (
                "goto_split:left",
                KeybindAction::Other(OtherKeybindAction {
                    name: "goto_split",
                    parameter: Some("left".to_owned()),
                }),
            ),
        ] {
            assert_eq!(decode_action(input), Ok(expected), "{input}");
        }
    }

    #[test]
    fn actions_new_in_ghostty_1_4_decode_as_other_actions() {
        for (input, name, parameter) in [
            ("move_tab_to_new_window", "move_tab_to_new_window", None),
            ("prompt_window_title", "prompt_window_title", None),
            (
                "set_window_title:build logs",
                "set_window_title",
                Some("build logs"),
            ),
            ("set_window_title:", "set_window_title", Some("")),
            ("open_config", "open_config", None),
            ("open_config:os_open", "open_config", Some("os_open")),
            ("open_config:new_window", "open_config", Some("new_window")),
        ] {
            assert_eq!(
                decode_action(input),
                Ok(KeybindAction::Other(OtherKeybindAction {
                    name,
                    parameter: parameter.map(str::to_owned),
                })),
                "{input}"
            );
        }
    }
}
