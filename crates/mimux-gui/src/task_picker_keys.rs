//! The task picker's own keys, which Ghostty has no keybinding actions for, so they stay fixed.
//! Keys that edit text reach the focused field; named keys and Alt chords run picker commands.

use gtk4::gdk;

use crate::{
    key_classes::main_key,
    window_shell::task_picker::{
        TaskPickerCommand, TaskPickerField, TaskPickerRelation, TaskPickerTab,
    },
};

/// What a key pressed while the picker shows does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerKey {
    /// The picker runs the command.
    Command(TaskPickerCommand),
    /// A window keybinding performed.
    Bound,
    /// The key edits the focused field, and reaches nothing else.
    Field,
}

/// Where a key pressed while the picker shows goes. The picker's own keys come first, since
/// Ghostty's default keybindings claim several of them, such as Alt+1 and Ctrl+Enter; a key the
/// picker leaves goes to the window's keybindings, which `perform_binding` performs, so the chord
/// that opened the picker closes it; a key neither takes edits the focused field.
pub fn task_picker_key(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
    focus: TaskPickerField,
    perform_binding: impl FnOnce() -> bool,
) -> TaskPickerKey {
    if let Some(command) = task_picker_command(key, modifiers, focus) {
        TaskPickerKey::Command(command)
    } else if perform_binding() {
        TaskPickerKey::Bound
    } else {
        TaskPickerKey::Field
    }
}

/// The command `key` with `modifiers` runs while `focus` holds the keyboard, if any.
#[must_use]
pub fn task_picker_command(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
    focus: TaskPickerField,
) -> Option<TaskPickerCommand> {
    let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
    if modifiers.contains(gdk::ModifierType::SUPER_MASK) {
        return None;
    }
    if modifiers.contains(gdk::ModifierType::ALT_MASK) {
        return if control {
            None
        } else {
            alt_command(key, shift)
        };
    }
    let search = focus == TaskPickerField::Search;
    Some(match main_key(key) {
        gdk::Key::Escape if search => TaskPickerCommand::Close,
        gdk::Key::Escape => TaskPickerCommand::Focus(TaskPickerField::Search),
        gdk::Key::Return => TaskPickerCommand::Dispatch(if control {
            TaskPickerTab::Current
        } else if shift {
            TaskPickerTab::NewInBackground
        } else {
            TaskPickerTab::New
        }),
        gdk::Key::Tab | gdk::Key::ISO_Left_Tab if !control => TaskPickerCommand::ToggleMark,
        gdk::Key::Up if search => TaskPickerCommand::Up,
        gdk::Key::Down if search => TaskPickerCommand::Down,
        gdk::Key::Up => TaskPickerCommand::WalkRecents { earlier: true },
        gdk::Key::Down => TaskPickerCommand::WalkRecents { earlier: false },
        // Ctrl+Page Up and Ctrl+Page Down are Ghostty's tab keybindings.
        gdk::Key::Page_Up if search && !control => TaskPickerCommand::First,
        gdk::Key::Page_Down if search && !control => TaskPickerCommand::Last,
        _ => return None,
    })
}

/// Alt with a letter changes an option, focuses a field, or marks the highlighted task's group or
/// blocker chain, with a digit toggles a snippet, and with Enter adds the search text as a task
/// without starting it; Shift cycles the agent and effort backward.
fn alt_command(key: gdk::Key, shift: bool) -> Option<TaskPickerCommand> {
    Some(match main_key(key) {
        gdk::Key::Return if !shift => TaskPickerCommand::AddNewTask,
        gdk::Key::a | gdk::Key::A => TaskPickerCommand::CycleAgent { forward: !shift },
        gdk::Key::e | gdk::Key::E => TaskPickerCommand::CycleEffort { forward: !shift },
        gdk::Key::m | gdk::Key::M if !shift => TaskPickerCommand::Focus(TaskPickerField::Model),
        gdk::Key::p | gdk::Key::P if !shift => TaskPickerCommand::Focus(TaskPickerField::Prompt),
        gdk::Key::r | gdk::Key::R if !shift => TaskPickerCommand::ResetOptions,
        gdk::Key::g | gdk::Key::G if !shift => {
            TaskPickerCommand::MarkRelated(TaskPickerRelation::Group)
        }
        gdk::Key::b | gdk::Key::B if !shift => {
            TaskPickerCommand::MarkRelated(TaskPickerRelation::BlockerChain)
        }
        _ if !shift => {
            let digit = key.to_unicode()?.to_digit(10)?;
            let position = usize::try_from(digit.checked_sub(1)?).ok()?;
            TaskPickerCommand::ToggleSnippet(position)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: gdk::ModifierType = gdk::ModifierType::empty();
    const CONTROL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;
    const SHIFT: gdk::ModifierType = gdk::ModifierType::SHIFT_MASK;
    const ALT: gdk::ModifierType = gdk::ModifierType::ALT_MASK;
    const SEARCH: TaskPickerField = TaskPickerField::Search;
    const MODEL: TaskPickerField = TaskPickerField::Model;
    const PROMPT: TaskPickerField = TaskPickerField::Prompt;

    fn assert_commands(
        cases: &[(
            gdk::Key,
            gdk::ModifierType,
            TaskPickerField,
            Option<TaskPickerCommand>,
        )],
    ) {
        for (key, modifiers, focus, expected) in cases {
            assert_eq!(
                task_picker_command(*key, *modifiers, *focus),
                *expected,
                "{key:?} {modifiers:?} {focus:?}"
            );
        }
    }

    #[test]
    fn named_keys_run_commands_by_field_and_text_keys_stay_with_it() {
        let dispatch = |tab| Some(TaskPickerCommand::Dispatch(tab));
        assert_commands(&[
            (
                gdk::Key::Return,
                PLAIN,
                SEARCH,
                dispatch(TaskPickerTab::New),
            ),
            (
                gdk::Key::KP_Enter,
                SHIFT,
                PROMPT,
                dispatch(TaskPickerTab::NewInBackground),
            ),
            (
                gdk::Key::Return,
                CONTROL,
                MODEL,
                dispatch(TaskPickerTab::Current),
            ),
            (
                gdk::Key::Escape,
                PLAIN,
                SEARCH,
                Some(TaskPickerCommand::Close),
            ),
            (
                gdk::Key::Escape,
                PLAIN,
                PROMPT,
                Some(TaskPickerCommand::Focus(SEARCH)),
            ),
            (
                gdk::Key::Tab,
                PLAIN,
                MODEL,
                Some(TaskPickerCommand::ToggleMark),
            ),
            (gdk::Key::Tab, CONTROL, SEARCH, None),
            (gdk::Key::Down, PLAIN, SEARCH, Some(TaskPickerCommand::Down)),
            (
                gdk::Key::Up,
                PLAIN,
                MODEL,
                Some(TaskPickerCommand::WalkRecents { earlier: true }),
            ),
            (
                gdk::Key::Down,
                PLAIN,
                PROMPT,
                Some(TaskPickerCommand::WalkRecents { earlier: false }),
            ),
            (
                gdk::Key::Page_Down,
                PLAIN,
                SEARCH,
                Some(TaskPickerCommand::Last),
            ),
            (gdk::Key::Page_Down, CONTROL, SEARCH, None),
            (gdk::Key::Page_Up, PLAIN, PROMPT, None),
            (gdk::Key::a, PLAIN, SEARCH, None),
            (gdk::Key::BackSpace, PLAIN, MODEL, None),
            (gdk::Key::Home, PLAIN, SEARCH, None),
        ]);
    }

    #[test]
    fn alt_chords_choose_options_fields_and_related_marks_and_shift_cycles_backward() {
        assert_commands(&[
            (
                gdk::Key::_1,
                ALT,
                PROMPT,
                Some(TaskPickerCommand::ToggleSnippet(0)),
            ),
            (
                gdk::Key::_9,
                ALT,
                SEARCH,
                Some(TaskPickerCommand::ToggleSnippet(8)),
            ),
            (gdk::Key::_0, ALT, SEARCH, None),
            (
                gdk::Key::Return,
                ALT,
                SEARCH,
                Some(TaskPickerCommand::AddNewTask),
            ),
            (
                gdk::Key::KP_Enter,
                ALT,
                PROMPT,
                Some(TaskPickerCommand::AddNewTask),
            ),
            (gdk::Key::Return, ALT.union(SHIFT), SEARCH, None),
            (
                gdk::Key::a,
                ALT,
                SEARCH,
                Some(TaskPickerCommand::CycleAgent { forward: true }),
            ),
            (
                gdk::Key::A,
                ALT.union(SHIFT),
                MODEL,
                Some(TaskPickerCommand::CycleAgent { forward: false }),
            ),
            (
                gdk::Key::E,
                ALT.union(SHIFT),
                SEARCH,
                Some(TaskPickerCommand::CycleEffort { forward: false }),
            ),
            (
                gdk::Key::m,
                ALT,
                SEARCH,
                Some(TaskPickerCommand::Focus(MODEL)),
            ),
            (
                gdk::Key::p,
                ALT,
                MODEL,
                Some(TaskPickerCommand::Focus(PROMPT)),
            ),
            (
                gdk::Key::r,
                ALT,
                PROMPT,
                Some(TaskPickerCommand::ResetOptions),
            ),
            (
                gdk::Key::g,
                ALT,
                SEARCH,
                Some(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group)),
            ),
            (
                gdk::Key::b,
                ALT,
                MODEL,
                Some(TaskPickerCommand::MarkRelated(
                    TaskPickerRelation::BlockerChain,
                )),
            ),
            (gdk::Key::r, ALT.union(CONTROL), SEARCH, None),
            (gdk::Key::a, gdk::ModifierType::SUPER_MASK, SEARCH, None),
        ]);
    }
}
