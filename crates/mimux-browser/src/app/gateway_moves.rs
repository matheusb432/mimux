//! What the application does when it moves to another box of the workspace: a settings page that
//! names a record by the number one box gave it would name another record on the new box, so it
//! returns to the list that page belongs to, where the record shows under the new box's number.

use leptos::prelude::*;
use leptos_router::{NavigateOptions, hooks::use_location};

use super::application_router::AppRoute;
use crate::views::connections::gateway::Gateway;

/// The route to show instead of `path` after a move to another box, when `path` names a record
/// by a box's own number: profiles, layouts, keybars, command menus, and actions are numbered
/// per box, while projects keep the identity every box gives them.
fn route_after_move(path: &str) -> Option<&'static str> {
    let numbered = [
        (AppRoute::ProfileSettings, AppRoute::TerminalPicker),
        (AppRoute::TerminalLayouts, AppRoute::TerminalLayouts),
        (AppRoute::TerminalKeybars, AppRoute::TerminalKeybars),
        (AppRoute::CommandPaletteMenus, AppRoute::CommandPaletteMenus),
        (AppRoute::TerminalActions, AppRoute::TerminalActions),
    ];
    numbered.into_iter().find_map(|(list, destination)| {
        let record = path
            .strip_prefix(list.path())?
            .strip_prefix('/')?
            .split('/')
            .next()?;
        (!record.is_empty() && record != "new").then(|| destination.path())
    })
}

/// Returns a page that names a record by a box's own number to its list after each move.
pub(super) fn leave_numbered_records_after_moves() {
    let gateway = expect_context::<Gateway>();
    let location = use_location();
    let navigate = leptos_router::hooks::use_navigate();
    Effect::new(move |previous: Option<u64>| {
        let generation = gateway.generation();
        if previous.is_some_and(|previous| previous != generation)
            && let Some(destination) = route_after_move(&location.pathname.get_untracked())
        {
            navigate(
                destination,
                NavigateOptions {
                    replace: true,
                    ..NavigateOptions::default()
                },
            );
        }
        generation
    });
}

#[cfg(test)]
mod tests {
    use super::route_after_move;

    #[test]
    fn pages_naming_a_boxs_own_numbers_return_to_their_lists() {
        for (path, expected) in [
            ("/settings/profiles/3", Some("/")),
            (
                "/settings/terminal/layout/layouts/12",
                Some("/settings/terminal/layout/layouts"),
            ),
            (
                "/settings/terminal/layout/keybars/4",
                Some("/settings/terminal/layout/keybars"),
            ),
            (
                "/settings/terminal/layout/menus/2",
                Some("/settings/terminal/layout/menus"),
            ),
            (
                "/settings/terminal/layout/actions/7/placements",
                Some("/settings/terminal/layout/actions"),
            ),
            ("/settings/terminal/layout/layouts", None),
            ("/settings/terminal/layout/layouts/new", None),
            ("/settings/projects/MUX", None),
            ("/workspaces/projects/mux/tower:1/terminal", None),
            ("/", None),
        ] {
            assert_eq!(route_after_move(path), expected, "{path}");
        }
    }
}
