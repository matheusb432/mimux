//! The catalog editor card's own keys, which Ghostty has no keybinding actions for, so they stay
//! fixed. Keys that edit text or move within a control reach the focused one; named keys and Ctrl
//! chords run card commands.

use gtk4::gdk;

use crate::{
    key_classes::{holds_chord_modifier, is_plain, main_key},
    window_shell::catalog_editor::{CatalogEditorCommand, CatalogEditorPage},
};

/// What the card shows and holds as a key arrives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CatalogEditorKeyContext {
    pub page: CatalogEditorPage,
    /// A confirmation covers the card, which then takes no other command.
    pub confirming: bool,
    /// The icon search has text.
    pub searching: bool,
    /// The focused text field holds an edit it can undo itself.
    pub text_edited: bool,
}

/// What a key pressed while the card shows does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CatalogEditorKey {
    /// The card runs the command.
    Command(CatalogEditorCommand),
    /// Empties the icon search.
    ClearSearch,
    /// Moves the keyboard to the next or previous control, staying within the card.
    MoveFocus { forward: bool },
    /// A window keybinding performed.
    Bound,
    /// The key goes to the focused control, and reaches nothing else.
    Control,
}

/// Where a key pressed while the card shows goes. The card's own keys come first; a key it leaves
/// goes to the window's keybindings, which `perform_binding` performs; a key neither takes reaches
/// the focused control.
pub fn catalog_editor_key(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
    context: CatalogEditorKeyContext,
    perform_binding: impl FnOnce() -> bool,
) -> CatalogEditorKey {
    if let Some(own) = own_key(key, modifiers, context) {
        own
    } else if perform_binding() {
        CatalogEditorKey::Bound
    } else {
        CatalogEditorKey::Control
    }
}

fn own_key(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
    context: CatalogEditorKeyContext,
) -> Option<CatalogEditorKey> {
    let key = main_key(key);
    match key {
        gdk::Key::Tab if is_plain(modifiers) => {
            return Some(CatalogEditorKey::MoveFocus { forward: true });
        }
        gdk::Key::Tab | gdk::Key::ISO_Left_Tab if !holds_chord_modifier(modifiers) => {
            return Some(CatalogEditorKey::MoveFocus { forward: false });
        }
        gdk::Key::Escape if is_plain(modifiers) => {
            return Some(if context.confirming {
                CatalogEditorKey::Command(CatalogEditorCommand::CancelConfirmation)
            } else if context.searching && context.page == CatalogEditorPage::Look {
                CatalogEditorKey::ClearSearch
            } else {
                CatalogEditorKey::Command(CatalogEditorCommand::Dismiss)
            });
        }
        _ => {}
    }
    if context.confirming || !is_control_alone(modifiers) {
        return None;
    }
    let command = match key {
        gdk::Key::s | gdk::Key::S => CatalogEditorCommand::Save,
        gdk::Key::z | gdk::Key::Z
            if context.page == CatalogEditorPage::Look && !context.text_edited =>
        {
            CatalogEditorCommand::UndoLook
        }
        gdk::Key::_1 | gdk::Key::KP_1 => CatalogEditorCommand::ShowPage(CatalogEditorPage::Look),
        gdk::Key::_2 | gdk::Key::KP_2 => CatalogEditorCommand::ShowPage(CatalogEditorPage::Details),
        _ => return None,
    };
    Some(CatalogEditorKey::Command(command))
}

/// Whether `modifiers` hold Ctrl and none of Shift, Alt, and Super.
fn is_control_alone(modifiers: gdk::ModifierType) -> bool {
    modifiers.contains(gdk::ModifierType::CONTROL_MASK)
        && is_plain(modifiers.difference(gdk::ModifierType::CONTROL_MASK))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: gdk::ModifierType = gdk::ModifierType::empty();
    const CONTROL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;
    const SHIFT: gdk::ModifierType = gdk::ModifierType::SHIFT_MASK;
    const ALT: gdk::ModifierType = gdk::ModifierType::ALT_MASK;
    const LOOK: CatalogEditorKeyContext = CatalogEditorKeyContext {
        page: CatalogEditorPage::Look,
        confirming: false,
        searching: false,
        text_edited: false,
    };
    const DETAILS: CatalogEditorKeyContext = CatalogEditorKeyContext {
        page: CatalogEditorPage::Details,
        ..LOOK
    };

    fn assert_keys(
        cases: &[(
            gdk::Key,
            gdk::ModifierType,
            CatalogEditorKeyContext,
            CatalogEditorKey,
        )],
    ) {
        for (key, modifiers, context, expected) in cases {
            assert_eq!(
                catalog_editor_key(*key, *modifiers, *context, || false),
                *expected,
                "{key:?} {modifiers:?} {context:?}"
            );
        }
    }

    const fn run(command: CatalogEditorCommand) -> CatalogEditorKey {
        CatalogEditorKey::Command(command)
    }

    #[test]
    fn escape_closes_the_confirmation_then_the_search_then_the_card() {
        let searching = CatalogEditorKeyContext {
            searching: true,
            ..LOOK
        };
        let confirming = CatalogEditorKeyContext {
            confirming: true,
            ..searching
        };
        let escape = gdk::Key::Escape;
        assert_keys(&[
            (
                escape,
                PLAIN,
                confirming,
                run(CatalogEditorCommand::CancelConfirmation),
            ),
            (escape, PLAIN, searching, CatalogEditorKey::ClearSearch),
            (escape, PLAIN, LOOK, run(CatalogEditorCommand::Dismiss)),
            (
                escape,
                PLAIN,
                CatalogEditorKeyContext {
                    searching: true,
                    ..DETAILS
                },
                run(CatalogEditorCommand::Dismiss),
            ),
            (escape, SHIFT, LOOK, CatalogEditorKey::Control),
        ]);
    }

    #[test]
    fn ctrl_chords_save_undo_and_switch_pages_and_a_confirmation_holds_them_back() {
        let edited = CatalogEditorKeyContext {
            text_edited: true,
            ..LOOK
        };
        let confirming = CatalogEditorKeyContext {
            confirming: true,
            ..LOOK
        };
        assert_keys(&[
            (
                gdk::Key::s,
                CONTROL,
                DETAILS,
                run(CatalogEditorCommand::Save),
            ),
            (gdk::Key::S, CONTROL, LOOK, run(CatalogEditorCommand::Save)),
            (
                gdk::Key::z,
                CONTROL,
                LOOK,
                run(CatalogEditorCommand::UndoLook),
            ),
            (gdk::Key::z, CONTROL, edited, CatalogEditorKey::Control),
            (gdk::Key::z, CONTROL, DETAILS, CatalogEditorKey::Control),
            (
                gdk::Key::Z,
                CONTROL.union(SHIFT),
                LOOK,
                CatalogEditorKey::Control,
            ),
            (
                gdk::Key::_1,
                CONTROL,
                DETAILS,
                run(CatalogEditorCommand::ShowPage(CatalogEditorPage::Look)),
            ),
            (
                gdk::Key::KP_2,
                CONTROL,
                LOOK,
                run(CatalogEditorCommand::ShowPage(CatalogEditorPage::Details)),
            ),
            (gdk::Key::_1, ALT, LOOK, CatalogEditorKey::Control),
            (gdk::Key::_1, PLAIN, LOOK, CatalogEditorKey::Control),
            (gdk::Key::s, CONTROL, confirming, CatalogEditorKey::Control),
            (gdk::Key::z, CONTROL, confirming, CatalogEditorKey::Control),
        ]);
    }

    #[test]
    fn tab_moves_between_controls_and_other_keys_stay_with_the_focused_one() {
        assert_keys(&[
            (
                gdk::Key::Tab,
                PLAIN,
                LOOK,
                CatalogEditorKey::MoveFocus { forward: true },
            ),
            (
                gdk::Key::ISO_Left_Tab,
                SHIFT,
                DETAILS,
                CatalogEditorKey::MoveFocus { forward: false },
            ),
            (gdk::Key::Tab, CONTROL, LOOK, CatalogEditorKey::Control),
            (gdk::Key::Down, PLAIN, LOOK, CatalogEditorKey::Control),
            (gdk::Key::Return, PLAIN, DETAILS, CatalogEditorKey::Control),
            (gdk::Key::a, CONTROL, DETAILS, CatalogEditorKey::Control),
        ]);
        assert_eq!(
            catalog_editor_key(gdk::Key::Tab, CONTROL, LOOK, || true),
            CatalogEditorKey::Bound
        );
    }
}
