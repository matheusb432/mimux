//! Where the window moves its keyboard when a control lets it go, when it redraws, when a side
//! panel opens or closes, and when paths are pasted into the terminal, decided in one place from
//! what holds the keyboard at that moment: the first surface that shows, in the order keys reach
//! them, or else the terminal.

use std::collections::BTreeSet;

/// What can hold the window's keyboard over or beside the terminal, in the order keys reach them.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Surface {
    /// The Resume confirmation, which takes every key while it shows.
    Resume,
    TaskPicker,
    CatalogEditor,
    Palette,
    /// The quake's session list.
    QuakeList,
    /// The needs-you sheet.
    Inbox,
    /// The file viewer card.
    Viewer,
    /// The Appearance panel in the slot, which takes the keyboard as it opens.
    Appearance,
}

/// What could hold the window's keyboard as it decides.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct KeyboardHolders {
    /// The page shows a terminal rather than the empty page.
    pub(super) terminal_shown: bool,
    /// The surfaces that show.
    pub(super) open: BTreeSet<Surface>,
}

/// Why the window decides where its keyboard goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum KeyboardMoment {
    /// A control let the keyboard go: a header control or the file viewer closed, files were
    /// picked, or the Agents panel opened a session.
    Released,
    /// Paths reached the shown terminal while the keyboard was on the content area, or nowhere.
    PastedOnContent,
    /// The window redrew.
    Redrawn {
        /// The page shows a terminal it did not show before.
        terminal_newly_shown: bool,
        /// A card over the stage, such as the palette, closed now and nothing took the keyboard
        /// back.
        card_closed: bool,
    },
    /// A side panel opened or closed.
    PanelChanged {
        /// The Appearance panel opened, taking the keyboard.
        appearance_opened: bool,
    },
}

/// Where the window moves its keyboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum KeyboardTarget {
    Terminal,
    TaskPicker,
    CatalogEditor,
    Palette,
    QuakeList,
    Inbox,
}

/// Where the keyboard goes at `moment`; none leaves it where it is.
pub(super) fn keyboard_target(
    holders: &KeyboardHolders,
    moment: KeyboardMoment,
) -> Option<KeyboardTarget> {
    use KeyboardMoment::{PanelChanged, PastedOnContent, Redrawn, Released};
    let terminal = holders.terminal_shown.then_some(KeyboardTarget::Terminal);
    let terminal_newly_shown = matches!(
        moment,
        Redrawn {
            terminal_newly_shown: true,
            ..
        }
    );
    // A panel that closed may have held the keyboard, and the toggle that changed one took it.
    let panel_changed = matches!(
        moment,
        PanelChanged {
            appearance_opened: false
        }
    );
    let card = |card| panel_changed.then_some(card);
    match holders.open.first() {
        Some(Surface::Resume) => None,
        // A card keeps the keyboard it takes as it opens.
        Some(Surface::TaskPicker) => card(KeyboardTarget::TaskPicker),
        Some(Surface::CatalogEditor) => card(KeyboardTarget::CatalogEditor),
        Some(Surface::Palette) => card(KeyboardTarget::Palette),
        Some(Surface::QuakeList) => card(KeyboardTarget::QuakeList),
        Some(Surface::Inbox) => card(KeyboardTarget::Inbox),
        // The viewer closes as another tab shows.
        Some(Surface::Viewer) => terminal.filter(|_| terminal_newly_shown),
        Some(Surface::Appearance) => terminal.filter(|_| terminal_newly_shown || panel_changed),
        None => terminal.filter(|_| {
            terminal_newly_shown
                || panel_changed
                || matches!(
                    moment,
                    Released
                        | PastedOnContent
                        | Redrawn {
                            card_closed: true,
                            ..
                        }
                )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SURFACES: [Surface; 8] = [
        Surface::Resume,
        Surface::TaskPicker,
        Surface::CatalogEditor,
        Surface::Palette,
        Surface::QuakeList,
        Surface::Inbox,
        Surface::Viewer,
        Surface::Appearance,
    ];

    const N: Option<KeyboardTarget> = None;
    const T: Option<KeyboardTarget> = Some(KeyboardTarget::Terminal);
    const TP: Option<KeyboardTarget> = Some(KeyboardTarget::TaskPicker);
    const C: Option<KeyboardTarget> = Some(KeyboardTarget::CatalogEditor);
    const P: Option<KeyboardTarget> = Some(KeyboardTarget::Palette);
    const L: Option<KeyboardTarget> = Some(KeyboardTarget::QuakeList);
    const I: Option<KeyboardTarget> = Some(KeyboardTarget::Inbox);

    const fn redrawn(terminal_newly_shown: bool, card_closed: bool) -> KeyboardMoment {
        KeyboardMoment::Redrawn {
            terminal_newly_shown,
            card_closed,
        }
    }

    const fn panel_changed(appearance_opened: bool) -> KeyboardMoment {
        KeyboardMoment::PanelChanged { appearance_opened }
    }

    fn holders(terminal_shown: bool, open: impl IntoIterator<Item = Surface>) -> KeyboardHolders {
        KeyboardHolders {
            terminal_shown,
            open: open.into_iter().collect(),
        }
    }

    /// Every combination of what could hold the keyboard.
    fn every_holders() -> impl Iterator<Item = KeyboardHolders> {
        (0..1_u16 << 9).map(|bits| {
            holders(
                bits & 1 != 0,
                SURFACES
                    .into_iter()
                    .enumerate()
                    .filter(move |(index, _)| bits & (2 << index) != 0)
                    .map(|(_, surface)| surface),
            )
        })
    }

    #[test]
    fn each_moment_moves_the_keyboard_to_what_holds_it() {
        // Each surface alone over a shown terminal, then the terminal alone, then the empty page.
        let columns: Vec<KeyboardHolders> = SURFACES
            .into_iter()
            .map(|surface| holders(true, [surface]))
            .chain([holders(true, []), holders(false, [])])
            .collect();
        #[rustfmt::skip]
        let table = [
            //                                Resume TaskPicker CatalogEditor Palette QuakeList Inbox Viewer Appearance Terminal EmptyPage
            (KeyboardMoment::Released,        [N,    N,         N,             N,      N,        N,    N,     N,         T,       N]),
            (KeyboardMoment::PastedOnContent, [N,    N,         N,             N,      N,        N,    N,     N,         T,       N]),
            (redrawn(false, false),           [N,    N,         N,             N,      N,        N,    N,     N,         N,       N]),
            (redrawn(false, true),            [N,    N,         N,             N,      N,        N,    N,     N,         T,       N]),
            (redrawn(true, false),            [N,    N,         N,             N,      N,        N,    T,     T,         T,       N]),
            (redrawn(true, true),             [N,    N,         N,             N,      N,        N,    T,     T,         T,       N]),
            (panel_changed(false),            [N,    TP,        C,             P,      L,        I,    N,     T,         T,       N]),
            (panel_changed(true),             [N,    N,         N,             N,      N,        N,    N,     N,         N,       N]),
        ];
        for (moment, targets) in table {
            for (holders, target) in columns.iter().zip(targets) {
                assert_eq!(
                    keyboard_target(holders, moment),
                    target,
                    "{holders:?} at {moment:?}"
                );
            }
        }
    }

    #[test]
    fn the_first_surface_in_the_order_keys_reach_them_decides_whatever_else_shows() {
        let moments = [
            KeyboardMoment::Released,
            KeyboardMoment::PastedOnContent,
            redrawn(false, true),
            redrawn(true, false),
            panel_changed(false),
            panel_changed(true),
        ];
        let cases = every_holders().flat_map(|all| moments.map(|moment| (all.clone(), moment)));
        for (all, moment) in cases {
            let first = holders(all.terminal_shown, all.open.first().copied());
            assert_eq!(
                keyboard_target(&all, moment),
                keyboard_target(&first, moment),
                "{all:?} at {moment:?}"
            );
        }
    }
}
