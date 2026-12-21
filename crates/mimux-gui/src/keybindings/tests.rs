use mimux_models::ghostty::config::keybind::{Keybind, KeybindError};
use mimux_terminal_engine::{KeyAction, Modifiers};

use super::*;

const CTRL_SHIFT: Modifiers = Modifiers::CONTROL.union(Modifiers::SHIFT);

/// A press of `key` typing `text`, whose unshifted character is `unshifted`.
fn press(key: Key, modifiers: Modifiers, text: Option<&str>, unshifted: Option<char>) -> KeyInput {
    KeyInput {
        modifiers,
        text: text.map(str::to_owned),
        unshifted,
        ..KeyInput::press(key)
    }
}

fn letter(key: Key, character: char, modifiers: Modifiers) -> KeyInput {
    let text = (!modifiers.intersects(Modifiers::CONTROL | Modifiers::ALT)).then(|| {
        if modifiers.contains(Modifiers::SHIFT) {
            character.to_ascii_uppercase().to_string()
        } else {
            character.to_string()
        }
    });
    KeyInput {
        modifiers,
        text,
        unshifted: Some(character),
        ..KeyInput::press(key)
    }
}

/// What the window does for the actions `bindings` binds to `key`.
fn window_effects(bindings: &Keybindings, key: &KeyInput) -> Vec<BindingEffect> {
    actions(bindings, key)
        .unwrap_or_default()
        .iter()
        .map(effect)
        .collect()
}

fn released(mut key: KeyInput) -> KeyInput {
    key.action = KeyAction::Release;
    key
}

fn trigger(text: &str) -> KeyTrigger {
    let (modifiers, key) = match text.rsplit_once('+') {
        Some((modifiers, key)) => (modifiers, key),
        None => ("", text),
    };
    let modifiers = modifiers
        .split('+')
        .filter(|name| !name.is_empty())
        .map(|name| match name {
            "ctrl" => Some(KeyModifier::Ctrl),
            "shift" => Some(KeyModifier::Shift),
            "alt" => Some(KeyModifier::Alt),
            "super" => Some(KeyModifier::Super),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .unwrap()
        .into_iter()
        .fold(KeyModifiers::EMPTY, KeyModifiers::with);
    let key = match key {
        "catch_all" => TriggerKey::CatchAll,
        key => match PhysicalKey::from_name(key) {
            Some(key) => TriggerKey::Physical(key),
            None => TriggerKey::Unicode(key.chars().next().unwrap()),
        },
    };
    KeyTrigger { modifiers, key }
}

fn keybind(
    flags: KeybindFlags,
    sequence: &str,
    action: KeybindAction,
) -> Result<Keybind, KeybindError> {
    Keybind::try_new(flags, sequence.split('>').map(trigger).collect(), action)
}

fn bind(sequence: &str, action: KeybindAction) -> KeybindDirective {
    KeybindDirective::Bind(keybind(KeybindFlags::EMPTY, sequence, action).unwrap())
}

fn flagged(flag: KeybindFlag, sequence: &str, action: KeybindAction) -> KeybindDirective {
    KeybindDirective::Bind(keybind(KeybindFlags::EMPTY.with(flag), sequence, action).unwrap())
}

fn table(name: &str) -> KeyTableName {
    KeyTableName::try_new(name.to_owned()).unwrap()
}

fn bindings(directives: &[KeybindDirective]) -> Keybindings {
    Keybindings::from_directives(directives).0
}

fn actions(bindings: &Keybindings, key: &KeyInput) -> Option<Vec<KeybindAction>> {
    match bindings.lookup(key)? {
        Binding::Actions(actions) => Some(actions.actions.clone()),
        Binding::Leader(_) => None,
    }
}

#[test]
fn a_shortcut_label_names_the_keys_that_perform_the_action_now() {
    let label = |directives: &[KeybindDirective]| {
        bindings(directives).shortcut_label(WindowAction::OpenPalette)
    };
    assert_eq!(label(&[]).as_deref(), Some("Ctrl+Shift+T"));

    let unbound = bind("ctrl+shift+t", KeybindAction::Unbind);
    assert_eq!(label(std::slice::from_ref(&unbound)), None);
    for (sequence, expected) in [
        ("super+alt+n", "Alt+Super+N"),
        ("ctrl+page_up", "Ctrl+Page Up"),
        ("ctrl+digit_1", "Ctrl+1"),
        ("ctrl+a>c", "Ctrl+A, C"),
    ] {
        assert_eq!(
            label(&[unbound.clone(), bind(sequence, KeybindAction::NewTab)]).as_deref(),
            Some(expected)
        );
    }
    assert_eq!(
        label(&[bind("f2", KeybindAction::NewTab)]).as_deref(),
        Some("F2"),
        "the shortest of several"
    );
}

#[test]
fn ghostty_defaults_bind_characters_case_insensitively_and_physical_keys_exactly() {
    let defaults = bindings(&[]);
    let copy = Some(vec![KeybindAction::CopyToClipboard(CopyFormat::Mixed)]);
    assert_eq!(actions(&defaults, &letter(Key::C, 'c', CTRL_SHIFT)), copy);
    // A typed capital matches the lowercase trigger.
    assert_eq!(
        actions(&defaults, &press(Key::C, CTRL_SHIFT, Some("C"), Some('c'))),
        copy
    );
    // A later default replaces an earlier one for the same trigger.
    assert_eq!(
        actions(&defaults, &letter(Key::W, 'w', CTRL_SHIFT)),
        Some(vec![KeybindAction::CloseTab(CloseTabMode::This)])
    );
    assert_eq!(
        actions(&defaults, &press(Key::Insert, Modifiers::SHIFT, None, None)),
        Some(vec![KeybindAction::PasteFromSelection])
    );
    // Ctrl+Shift+Comma types `<`; the unshifted comma matches.
    assert_eq!(
        actions(
            &defaults,
            &press(Key::Comma, CTRL_SHIFT, Some("<"), Some(','))
        ),
        Some(vec![KeybindAction::ReloadConfig])
    );
    assert_eq!(
        actions(
            &defaults,
            &press(Key::Digit2, Modifiers::ALT, Some("2"), Some('2'))
        ),
        Some(vec![KeybindAction::GotoTab(2)])
    );
    // Locks do not take part in matching.
    assert_eq!(
        actions(
            &defaults,
            &press(
                Key::PageDown,
                Modifiers::CONTROL | Modifiers::NUM_LOCK | Modifiers::CAPS_LOCK,
                None,
                None
            )
        ),
        Some(vec![KeybindAction::NextTab])
    );
    for unbound in [
        letter(Key::B, 'b', Modifiers::CONTROL),
        letter(Key::C, 'c', Modifiers::CONTROL),
        letter(Key::S, 's', Modifiers::ALT),
        press(Key::Enter, Modifiers::SHIFT, None, None),
    ] {
        assert_eq!(defaults.lookup(&unbound), None, "{unbound:?}");
    }
}

#[test]
fn unbind_and_clear_leave_keys_for_the_program() {
    let unbound = bindings(&[
        bind("ctrl+shift+c", KeybindAction::Unbind),
        bind("alt+digit_1", KeybindAction::Unbind),
        bind("alt+1", KeybindAction::Unbind),
    ]);
    assert_eq!(unbound.lookup(&letter(Key::C, 'c', CTRL_SHIFT)), None);
    assert_eq!(
        unbound.lookup(&press(Key::Digit1, Modifiers::ALT, Some("1"), Some('1'))),
        None
    );
    assert!(
        unbound
            .lookup(&press(Key::Digit2, Modifiers::ALT, Some("2"), Some('2')))
            .is_some()
    );

    let cleared = bindings(&[
        KeybindDirective::Clear,
        bind("ctrl+shift+t", KeybindAction::NewTab),
    ]);
    assert_eq!(cleared.lookup(&letter(Key::C, 'c', CTRL_SHIFT)), None);
    assert_eq!(
        actions(&cleared, &letter(Key::T, 't', CTRL_SHIFT)),
        Some(vec![KeybindAction::NewTab])
    );
}

#[test]
fn sequences_nest_and_unbinding_one_restores_what_its_leader_replaced() {
    let tab = KeybindAction::NewTab;
    let next = KeybindAction::NextTab;
    let removed = bindings(&[
        bind("ctrl+a>n", next.clone()),
        bind("ctrl+a>n", KeybindAction::Unbind),
    ]);
    assert_eq!(
        removed.lookup(&letter(Key::A, 'a', Modifiers::CONTROL)),
        None
    );

    let kept = bindings(&[
        bind("ctrl+a>n", next.clone()),
        bind("ctrl+a>p", KeybindAction::PreviousTab),
        bind("ctrl+a>n", KeybindAction::Unbind),
    ]);
    let leader = match kept.lookup(&letter(Key::A, 'a', Modifiers::CONTROL)) {
        Some(Binding::Leader(leader)) => Some(leader),
        _ => None,
    };
    assert_eq!(leader.map(|leader| leader.bindings.len()), Some(1));

    let restored = bindings(&[
        bind("ctrl+a", tab.clone()),
        bind("ctrl+a>x", KeybindAction::Unbind),
    ]);
    assert_eq!(
        actions(&restored, &letter(Key::A, 'a', Modifiers::CONTROL)),
        Some(vec![tab])
    );
}

#[test]
fn chains_append_to_the_last_binding_until_an_unbind_or_clear() {
    let (chained, report) = Keybindings::from_directives(&[
        bind("ctrl+shift+y", KeybindAction::Text(b"a".to_vec())),
        KeybindDirective::Chain(KeybindAction::NextTab),
        bind("ctrl+shift+u", KeybindAction::Unbind),
        KeybindDirective::Chain(KeybindAction::PreviousTab),
        bind("ctrl+shift+u", KeybindAction::NewTab),
        KeybindDirective::Chain(KeybindAction::Unbind),
    ]);
    assert_eq!(
        actions(&chained, &letter(Key::Y, 'y', CTRL_SHIFT)),
        Some(vec![
            KeybindAction::Text(b"a".to_vec()),
            KeybindAction::NextTab
        ])
    );
    assert_eq!(report.invalid_chains, 2);
    assert_eq!(
        actions(&chained, &letter(Key::U, 'u', CTRL_SHIFT)),
        Some(vec![KeybindAction::NewTab])
    );
}

#[test]
fn the_report_names_unsupported_actions_once_and_global_bindings() {
    let split = || {
        KeybindAction::Other(OtherKeybindAction {
            name: "goto_split",
            parameter: Some("next".to_owned()),
        })
    };
    let (_, report) = Keybindings::from_directives(&[
        bind("ctrl+shift+o", split()),
        bind("ctrl+shift+e", split()),
        bind("ctrl+shift+m", KeybindAction::ClearScreen),
        bind("ctrl+shift+c", KeybindAction::Unbind),
        flagged(
            KeybindFlag::Global,
            "ctrl+grave_accent",
            KeybindAction::NewTab,
        ),
    ]);
    assert_eq!(report.unsupported_actions, ["goto_split", "clear_screen"]);
    assert!(report.global_bindings);
    assert_eq!(
        Keybindings::from_directives(&[]).1,
        KeybindingReport::default()
    );
}

#[test]
fn actions_map_to_the_window_the_terminal_or_the_keyboard() {
    assert_eq!(
        effect(&KeybindAction::Csi("42~".to_owned())),
        BindingEffect::Terminal(BindingAction::Write(b"\x1b[42~".to_vec()))
    );
    assert_eq!(
        effect(&KeybindAction::CopyToClipboard(CopyFormat::Vt)),
        BindingEffect::Terminal(BindingAction::CopySelection(ClipboardDestination::Standard))
    );
    assert_eq!(
        effect(&KeybindAction::NewTab),
        BindingEffect::Window(WindowAction::OpenPalette)
    );
    assert_eq!(
        effect(&KeybindAction::CloseSurface),
        BindingEffect::Window(WindowAction::CloseTab(CloseTabMode::This))
    );
    assert_eq!(
        effect(&KeybindAction::ScrollPageLines(-3)),
        BindingEffect::Terminal(BindingAction::ScrollViewport(ViewportScroll::Rows(-3)))
    );
    assert_eq!(
        effect(&KeybindAction::Other(OtherKeybindAction {
            name: "quit",
            parameter: None
        })),
        BindingEffect::Window(WindowAction::CloseWindow)
    );
    assert_eq!(
        effect(&KeybindAction::Other(OtherKeybindAction {
            name: "toggle_tab_overview",
            parameter: None
        })),
        BindingEffect::Window(WindowAction::ToggleAgentsPanel)
    );
    assert_eq!(
        effect(&KeybindAction::Other(OtherKeybindAction {
            name: "inspector",
            parameter: Some("toggle".to_owned())
        })),
        BindingEffect::Window(WindowAction::ToggleBranchesPanel)
    );
    assert_eq!(
        effect(&KeybindAction::Other(OtherKeybindAction {
            name: "inspector",
            parameter: Some("show".to_owned())
        })),
        BindingEffect::Unsupported("inspector")
    );
    assert_eq!(
        effect(&KeybindAction::Other(OtherKeybindAction {
            name: "open_config",
            parameter: None
        })),
        BindingEffect::Window(WindowAction::OpenSettings)
    );
    assert_eq!(
        effect(&KeybindAction::MoveTab(-2)),
        BindingEffect::Window(WindowAction::MoveTab(-2))
    );
    assert_eq!(
        effect(&KeybindAction::ClearScreen),
        BindingEffect::Unsupported("clear_screen")
    );
}

#[test]
fn every_new_split_toggles_the_task_picker_and_ghostty_binds_two() {
    for parameter in [None, Some("right"), Some("down"), Some("left"), Some("up")] {
        assert_eq!(
            effect(&KeybindAction::Other(OtherKeybindAction {
                name: "new_split",
                parameter: parameter.map(str::to_owned),
            })),
            BindingEffect::Window(WindowAction::ToggleTaskPicker),
            "{parameter:?}"
        );
    }
    let defaults = bindings(&[]);
    for key in [
        letter(Key::O, 'o', CTRL_SHIFT),
        letter(Key::E, 'e', CTRL_SHIFT),
    ] {
        assert_eq!(
            window_effects(&defaults, &key),
            [BindingEffect::Window(WindowAction::ToggleTaskPicker)],
            "{key:?}"
        );
    }
}

#[test]
fn the_task_picker_takes_its_keys_before_the_window_keybindings_and_leaves_them_the_rest() {
    use gtk4::gdk;

    use crate::{
        task_picker_keys::{TaskPickerKey, task_picker_key},
        window_shell::task_picker::{TaskPickerCommand, TaskPickerField, TaskPickerTab},
    };

    let defaults = bindings(&[]);
    let alt = Modifiers::ALT;
    // Ghostty's defaults bind keys the picker uses for itself.
    let claimed = [
        (
            press(Key::Digit1, alt, Some("1"), Some('1')),
            (gdk::Key::_1, gdk::ModifierType::ALT_MASK),
            TaskPickerCommand::ToggleSnippet(0),
            WindowAction::GotoTab(1),
        ),
        (
            press(Key::Digit9, alt, Some("9"), Some('9')),
            (gdk::Key::_9, gdk::ModifierType::ALT_MASK),
            TaskPickerCommand::ToggleSnippet(8),
            WindowAction::LastTab,
        ),
        (
            press(Key::Enter, Modifiers::CONTROL, None, None),
            (gdk::Key::Return, gdk::ModifierType::CONTROL_MASK),
            TaskPickerCommand::Dispatch(TaskPickerTab::Current),
            WindowAction::ToggleFullscreen,
        ),
    ];
    for (input, (key, modifiers), command, action) in claimed {
        assert_eq!(
            window_effects(&defaults, &input),
            [BindingEffect::Window(action)]
        );
        let mut consulted = false;
        let routed = task_picker_key(key, modifiers, TaskPickerField::Search, || {
            consulted = true;
            true
        });
        assert_eq!(routed, TaskPickerKey::Command(command));
        assert!(!consulted, "{key:?} reached the keybindings");
    }

    // The chord that opened the picker reaches the keybindings, which close it.
    let control_shift = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
    assert_eq!(
        task_picker_key(gdk::Key::O, control_shift, TaskPickerField::Prompt, || true),
        TaskPickerKey::Bound
    );
    // Typing edits the focused field.
    assert_eq!(
        task_picker_key(
            gdk::Key::a,
            gdk::ModifierType::empty(),
            TaskPickerField::Search,
            || false
        ),
        TaskPickerKey::Field
    );
}

#[test]
fn the_catalog_editors_chords_are_no_default_keybindings() {
    let defaults = bindings(&[]);
    for (key, character) in [
        (Key::Digit1, '1'),
        (Key::Digit2, '2'),
        (Key::S, 's'),
        (Key::Z, 'z'),
    ] {
        assert_eq!(
            window_effects(&defaults, &letter(key, character, Modifiers::CONTROL)),
            [],
            "{key:?}"
        );
    }
}

#[test]
fn font_size_changes_clamp_as_ghostty_does() {
    assert_eq!(FontSizeChange::Increase(1.0).apply(12.0, 13.0), 13.0);
    assert_eq!(FontSizeChange::Increase(-4.0).apply(12.0, 13.0), 12.0);
    assert_eq!(FontSizeChange::Increase(400.0).apply(12.0, 13.0), 255.0);
    assert_eq!(FontSizeChange::Decrease(20.0).apply(12.0, 13.0), 1.0);
    assert_eq!(FontSizeChange::Set(0.5).apply(12.0, 13.0), 1.0);
    assert_eq!(FontSizeChange::Reset.apply(30.0, 13.0), 13.0);
}

mod keyboard {
    use super::*;

    fn keyboard(directives: &[KeybindDirective]) -> KeyboardBindings {
        KeyboardBindings::new(bindings(directives))
    }

    fn bound(press: KeyPress) -> BoundKey {
        match press {
            KeyPress::Bound(bound) => Some(bound),
            KeyPress::Unbound { .. } | KeyPress::Swallowed => None,
        }
        .unwrap()
    }

    fn unbound(flushed: Vec<KeyInput>) -> KeyPress {
        KeyPress::Unbound { flushed }
    }

    fn sent(keys: Vec<KeyInput>) -> Settlement {
        Settlement {
            keys,
            unless_performed: false,
        }
    }

    #[test]
    fn a_performable_binding_that_does_not_perform_sends_its_key() {
        let mut keyboard = keyboard(&[]);
        let paste = letter(Key::V, 'v', CTRL_SHIFT);
        let binding = bound(keyboard.key(&paste.clone()));
        assert_eq!(
            keyboard.settle(binding, ActionOutcome::NotPerformed),
            sent(vec![paste.clone()])
        );
        assert_eq!(keyboard.key(&released(paste)), unbound(Vec::new()));

        let copy = letter(Key::C, 'c', CTRL_SHIFT);
        let binding = bound(keyboard.key(&copy.clone()));
        assert_eq!(
            keyboard.settle(binding, ActionOutcome::TerminalDecides),
            Settlement {
                keys: vec![copy],
                unless_performed: true
            }
        );
    }

    #[test]
    fn a_consumed_binding_swallows_its_press_and_releases() {
        let mut keyboard = keyboard(&[]);
        let new_tab = letter(Key::T, 't', CTRL_SHIFT);
        let binding = bound(keyboard.key(&new_tab.clone()));
        assert_eq!(binding.actions().actions(), [KeybindAction::NewTab]);
        assert_eq!(
            keyboard.settle(binding, ActionOutcome::Performed),
            Settlement::default()
        );
        assert_eq!(
            keyboard.key(&released(new_tab.clone())),
            KeyPress::Swallowed
        );
        assert_eq!(keyboard.key(&released(new_tab)), KeyPress::Swallowed);
        let other = letter(Key::X, 'x', Modifiers::empty());
        assert_eq!(keyboard.key(&released(other)), unbound(Vec::new()));
        // Not performing does not let a binding without `performable:` through.
        let binding = bound(keyboard.key(&letter(Key::W, 'w', CTRL_SHIFT)));
        assert_eq!(
            keyboard.settle(binding, ActionOutcome::NotPerformed),
            Settlement::default()
        );
    }

    #[test]
    fn bindings_that_perform_nothing_leave_their_keys_to_the_program() {
        let split = KeybindAction::Other(OtherKeybindAction {
            name: "goto_split",
            parameter: Some("next".to_owned()),
        });
        let mut keyboard = keyboard(&[
            bind("ctrl+a>s", split.clone()),
            bind("ctrl+shift+y", split),
            KeybindDirective::Chain(KeybindAction::NextTab),
        ]);
        // Ghostty's default Ctrl+Shift+N opens a window.
        let default_window = letter(Key::N, 'n', CTRL_SHIFT);
        assert_eq!(keyboard.key(&default_window.clone()), unbound(Vec::new()));
        assert_eq!(keyboard.key(&released(default_window)), unbound(Vec::new()));

        let leader = letter(Key::A, 'a', Modifiers::CONTROL);
        assert_eq!(keyboard.key(&leader.clone()), KeyPress::Swallowed);
        let sequence_split = letter(Key::S, 's', Modifiers::empty());
        assert_eq!(keyboard.key(&sequence_split), unbound(vec![leader]));

        // A chained action mimux-gui performs keeps the binding.
        let chained = bound(keyboard.key(&letter(Key::Y, 'y', CTRL_SHIFT)));
        assert_eq!(chained.actions().actions()[1], KeybindAction::NextTab);
    }

    #[test]
    fn ghostty_1_4_defaults_move_tabs_on_page_keys_and_leave_prompt_jumps_to_the_program() {
        let mut keyboard = keyboard(&[]);
        for (key, offset) in [(Key::PageUp, -1), (Key::PageDown, 1)] {
            let chord = press(key, CTRL_SHIFT, None, None);
            let binding = bound(keyboard.key(&chord.clone()));
            assert_eq!(
                binding.actions().actions(),
                [KeybindAction::MoveTab(offset)]
            );
            // With nowhere to move the tab, the key reaches the program.
            assert_eq!(
                keyboard.settle(binding, ActionOutcome::NotPerformed),
                sent(vec![chord.clone()])
            );
            assert_eq!(keyboard.key(&released(chord)), unbound(Vec::new()));
        }
        // mimux-gui has no prompt marks to jump between, so Ghostty's `jump_to_prompt` keys
        // reach the program.
        for key in [Key::ArrowUp, Key::ArrowDown] {
            let chord = press(key, CTRL_SHIFT, None, None);
            assert_eq!(keyboard.key(&chord.clone()), unbound(Vec::new()));
            assert_eq!(keyboard.key(&released(chord)), unbound(Vec::new()));
        }
    }

    #[test]
    fn unconsumed_bindings_send_their_key_after_the_actions() {
        let mut keyboard = keyboard(&[flagged(
            KeybindFlag::Unconsumed,
            "ctrl+b",
            KeybindAction::NextTab,
        )]);
        let key = letter(Key::B, 'b', Modifiers::CONTROL);
        let binding = bound(keyboard.key(&key.clone()));
        assert_eq!(
            keyboard.settle(binding, ActionOutcome::Performed),
            sent(vec![key])
        );
    }

    #[test]
    fn sequences_queue_their_keys_until_they_bind_or_fail() {
        let mut keyboard = keyboard(&[bind("ctrl+a>n", KeybindAction::NextTab)]);
        let leader = letter(Key::A, 'a', Modifiers::CONTROL);
        assert_eq!(keyboard.key(&leader.clone()), KeyPress::Swallowed);
        // A modifier on its own keeps the sequence going.
        let shift = press(Key::ShiftLeft, Modifiers::SHIFT, None, None);
        assert_eq!(keyboard.key(&shift), unbound(Vec::new()));
        let binding = bound(keyboard.key(&letter(Key::N, 'n', Modifiers::empty())));
        assert_eq!(
            keyboard.settle(binding, ActionOutcome::Performed),
            Settlement::default()
        );

        assert_eq!(keyboard.key(&leader.clone()), KeyPress::Swallowed);
        let miss = letter(Key::X, 'x', Modifiers::empty());
        assert_eq!(keyboard.key(&miss.clone()), unbound(vec![leader.clone()]));
        // The sequence ended, so the next key matches from the root again.
        assert_eq!(keyboard.key(&miss), unbound(Vec::new()));

        // An `end_key_sequence` binding sends the swallowed keys and swallows its own.
        let mut keyboard = self::keyboard(&[bind("ctrl+a>escape", KeybindAction::EndKeySequence)]);
        assert_eq!(keyboard.key(&leader.clone()), KeyPress::Swallowed);
        let mut binding = bound(keyboard.key(&press(Key::Escape, Modifiers::empty(), None, None)));
        assert!(keyboard.perform(&mut binding, &KeyboardAction::EndSequence));
        assert_eq!(
            keyboard.settle(binding, ActionOutcome::Performed),
            sent(vec![leader])
        );
    }

    #[test]
    fn a_catch_all_ignore_ends_failed_sequences_silently() {
        let mut keyboard = keyboard(&[
            bind("ctrl+a>n", KeybindAction::NextTab),
            bind("catch_all", KeybindAction::Ignore),
        ]);
        assert_eq!(
            keyboard.key(&letter(Key::A, 'a', Modifiers::CONTROL)),
            KeyPress::Swallowed
        );
        assert_eq!(
            keyboard.key(&letter(Key::X, 'x', Modifiers::empty())),
            KeyPress::Swallowed
        );
        let ignored = bound(keyboard.key(&letter(Key::X, 'x', Modifiers::empty())));
        assert_eq!(
            keyboard.settle(ignored, ActionOutcome::Performed),
            Settlement::default()
        );
    }

    #[test]
    fn tables_shadow_the_root_from_the_innermost_and_once_tables_end_after_a_binding() {
        let tabs = table("tabs");
        let directives = [
            KeybindDirective::BindInTable {
                table: tabs.clone(),
                keybind: keybind(KeybindFlags::EMPTY, "n", KeybindAction::NextTab).unwrap(),
            },
            bind("n", KeybindAction::Text(b"root".to_vec())),
        ];
        let n = letter(Key::N, 'n', Modifiers::empty());
        let mut keyboard = keyboard(&directives);
        let mut activator = bound(keyboard.key(&letter(Key::T, 't', CTRL_SHIFT)));
        let activate = |once| KeyboardAction::ActivateTable {
            table: tabs.clone(),
            once,
        };
        assert!(keyboard.perform(&mut activator, &activate(true)));
        assert!(!keyboard.perform(&mut activator, &activate(true)));
        assert!(!keyboard.perform(
            &mut activator,
            &KeyboardAction::ActivateTable {
                table: table("missing"),
                once: false
            }
        ));
        let in_table = bound(keyboard.key(&n.clone()));
        assert_eq!(in_table.actions().actions(), [KeybindAction::NextTab]);
        let at_root = bound(keyboard.key(&n.clone()));
        assert_eq!(
            at_root.actions().actions(),
            [KeybindAction::Text(b"root".to_vec())]
        );

        assert!(keyboard.perform(&mut activator, &activate(false)));
        assert!(
            keyboard
                .window_binding(&n)
                .is_some_and(|actions| actions.actions() == [KeybindAction::NextTab])
        );
        assert!(keyboard.perform(&mut activator, &KeyboardAction::DeactivateAllTables));
        assert!(!keyboard.perform(&mut activator, &KeyboardAction::DeactivateTable));
    }

    #[test]
    fn new_bindings_drop_sequences_and_tables() {
        let mut keyboard = keyboard(&[bind("ctrl+a>n", KeybindAction::NextTab)]);
        let leader = letter(Key::A, 'a', Modifiers::CONTROL);
        assert_eq!(keyboard.key(&leader.clone()), KeyPress::Swallowed);
        keyboard.set_bindings(bindings(&[]));
        assert_eq!(
            keyboard.key(&letter(Key::N, 'n', Modifiers::empty())),
            unbound(Vec::new())
        );
        // Outside the terminal, keys leading sequences are not bindings.
        let keyboard = self::keyboard(&[bind("ctrl+a>n", KeybindAction::NextTab)]);
        assert!(keyboard.window_binding(&leader).is_none());
    }
}
