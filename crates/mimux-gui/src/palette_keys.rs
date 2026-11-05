//! The palette's own keys, which Ghostty has no keybinding actions for, so they stay fixed. Keys
//! that edit text reach the search field; named keys and chords run palette commands. Window
//! keybindings, such as switching tabs, reach the window before the palette sees a key.

use gtk4::gdk;
use mimux_gui::window_shell::palette::{PaletteCommand, PalettePage};

/// The command `key` with `modifiers` runs on `page`, if any.
pub(crate) fn palette_command(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
    page: PalettePage,
) -> Option<PaletteCommand> {
    let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
    let alt = modifiers.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK);
    if alt {
        return None;
    }
    let projects = matches!(page, PalettePage::Projects(_));
    Some(match key {
        gdk::Key::Escape => PaletteCommand::Dismiss,
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => PaletteCommand::Activate,
        gdk::Key::Up | gdk::Key::KP_Up if shift && projects => {
            PaletteCommand::MoveProject { toward_start: true }
        }
        gdk::Key::Down | gdk::Key::KP_Down if shift && projects => PaletteCommand::MoveProject {
            toward_start: false,
        },
        gdk::Key::Up | gdk::Key::KP_Up => PaletteCommand::Up,
        gdk::Key::Down | gdk::Key::KP_Down => PaletteCommand::Down,
        // Ctrl+Page Up and Ctrl+Page Down are Ghostty's tab keybindings.
        gdk::Key::Page_Up | gdk::Key::KP_Page_Up | gdk::Key::Home if !control => {
            PaletteCommand::First
        }
        gdk::Key::Page_Down | gdk::Key::KP_Page_Down | gdk::Key::End if !control => {
            PaletteCommand::Last
        }
        gdk::Key::Right | gdk::Key::KP_Right if page == PalettePage::Hosts => {
            PaletteCommand::ToggleHostDiagnostics
        }
        gdk::Key::Right | gdk::Key::KP_Right if page == PalettePage::Profiles => {
            PaletteCommand::EditProjects
        }
        gdk::Key::Left | gdk::Key::KP_Left if page == PalettePage::Sessions => {
            PaletteCommand::CycleHost { forward: false }
        }
        gdk::Key::Right | gdk::Key::KP_Right if page == PalettePage::Sessions => {
            PaletteCommand::CycleHost { forward: true }
        }
        gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab => PaletteCommand::NextPage,
        gdk::Key::Delete | gdk::Key::KP_Delete | gdk::Key::k | gdk::Key::K if control => {
            PaletteCommand::Kill
        }
        gdk::Key::Delete | gdk::Key::KP_Delete if page == PalettePage::Sessions => {
            PaletteCommand::CloseTab
        }
        gdk::Key::s | gdk::Key::S if control && projects => PaletteCommand::SaveProjects,
        gdk::Key::F5 => PaletteCommand::Refresh,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileId;

    use super::*;

    #[test]
    fn named_keys_run_commands_by_page_and_text_keys_stay_with_the_search() {
        let plain = gdk::ModifierType::empty();
        let control = gdk::ModifierType::CONTROL_MASK;
        let shift = gdk::ModifierType::SHIFT_MASK;
        let projects = PalettePage::Projects(ProfileId::try_new(1).unwrap());
        let sessions = PalettePage::Sessions;
        for (key, modifiers, page, expected) in [
            (
                gdk::Key::Right,
                plain,
                PalettePage::Hosts,
                Some(PaletteCommand::ToggleHostDiagnostics),
            ),
            (
                gdk::Key::Return,
                plain,
                sessions,
                Some(PaletteCommand::Activate),
            ),
            (
                gdk::Key::Delete,
                control,
                sessions,
                Some(PaletteCommand::Kill),
            ),
            (
                gdk::Key::Delete,
                plain,
                sessions,
                Some(PaletteCommand::CloseTab),
            ),
            (gdk::Key::Delete, plain, projects, None),
            (
                gdk::Key::Right,
                plain,
                sessions,
                Some(PaletteCommand::CycleHost { forward: true }),
            ),
            (
                gdk::Key::Right,
                plain,
                PalettePage::Profiles,
                Some(PaletteCommand::EditProjects),
            ),
            (
                gdk::Key::Up,
                shift,
                projects,
                Some(PaletteCommand::MoveProject { toward_start: true }),
            ),
            (gdk::Key::Up, shift, sessions, Some(PaletteCommand::Up)),
            (
                gdk::Key::s,
                control,
                projects,
                Some(PaletteCommand::SaveProjects),
            ),
            (gdk::Key::s, plain, projects, None),
            (gdk::Key::BackSpace, plain, sessions, None),
            (
                gdk::Key::Return,
                gdk::ModifierType::ALT_MASK,
                sessions,
                None,
            ),
        ] {
            assert_eq!(
                palette_command(key, modifiers, page),
                expected,
                "{key:?} {modifiers:?} {page:?}"
            );
        }
    }
}
