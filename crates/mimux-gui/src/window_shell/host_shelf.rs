//! Which tabs the tab row tucks away while their host is away, asleep or off as the serving box
//! infers or as the host announced, and where the window shows instead of such a tab.
//!
//! The tucked tabs keep their places among the window's tabs, so they return to them when the
//! host answers. Every other reason a host does not answer keeps its tabs in the row.

use std::collections::HashSet;

use mimux_models::{RemoteHost, RemoteHostUnavailable, terminal_catalog::TerminalCatalog};

use super::{WindowFocus, WindowShell, palette::PalettePage, tabs::NativeTabId};

/// An away host and its tabs that the tab row tucks behind one chip, in tab order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostShelf {
    pub unavailable: RemoteHostUnavailable,
    pub tabs: Vec<NativeTabId>,
}

impl HostShelf {
    #[must_use]
    pub const fn host(&self) -> &RemoteHost {
        self.unavailable.host()
    }

    /// What the shelf's chip says to a tooltip or a screen reader, such as
    /// "tower, asleep or off, 3 tabs".
    #[must_use]
    pub fn label(&self) -> String {
        let count = self.tabs.len();
        let tabs = if count == 1 { "tab" } else { "tabs" };
        format!("{}, asleep or off, {count} {tabs}", self.host())
    }
}

/// The configured hosts that are away, in configuration order.
#[must_use]
pub fn away_hosts(catalog: Option<&TerminalCatalog>) -> Vec<RemoteHostUnavailable> {
    catalog
        .into_iter()
        .flat_map(|catalog| &catalog.remote_hosts)
        .filter_map(mimux_models::RemoteHostSessions::unavailable)
        .filter(|unavailable| unavailable.cause().is_away())
        .collect()
}

/// One shelf per host of `away` holding the tabs of `tabs` that run there, in `away`'s order.
/// The tab the window shows stays in the row, whatever its host; a host without a tucked tab has
/// no shelf.
#[must_use]
pub fn host_shelves<'a>(
    tabs: impl IntoIterator<Item = (NativeTabId, Option<&'a RemoteHost>)>,
    away: &[RemoteHostUnavailable],
    shown: Option<NativeTabId>,
) -> Vec<HostShelf> {
    let mut shelves: Vec<HostShelf> = away
        .iter()
        .map(|unavailable| HostShelf {
            unavailable: unavailable.clone(),
            tabs: Vec::new(),
        })
        .collect();
    for (id, host) in tabs {
        if Some(id) == shown {
            continue;
        }
        if let Some(shelf) = shelves.iter_mut().find(|shelf| Some(shelf.host()) == host) {
            shelf.tabs.push(id);
        }
    }
    shelves.retain(|shelf| !shelf.tabs.is_empty());
    shelves
}

/// The tab of `row` nearest to `from` that `lands` accepts, the following one when two are as
/// near, as closing a tab shows the one after it; none when no other tab is accepted.
#[must_use]
pub fn landing_tab(
    row: &[NativeTabId],
    from: NativeTabId,
    lands: impl Fn(NativeTabId) -> bool,
) -> Option<NativeTabId> {
    let origin = row.iter().position(|id| *id == from)?;
    row.iter()
        .enumerate()
        .filter(|(index, id)| *index != origin && lands(**id))
        .min_by_key(|(index, _)| (index.abs_diff(origin), *index < origin))
        .map(|(_, id)| *id)
}

impl WindowShell {
    /// The away hosts whose tabs the tab row tucks away, each with those tabs.
    #[must_use]
    pub fn host_shelves(&self) -> Vec<HostShelf> {
        host_shelves(
            self.tabs
                .sessions()
                .iter()
                .map(|tab| (tab.id(), tab.session().host())),
            &away_hosts(self.catalog.as_ref()),
            self.tabs.shown_in_row(),
        )
    }

    pub(super) fn tucked_tabs(&self) -> HashSet<NativeTabId> {
        self.host_shelves()
            .into_iter()
            .flat_map(|shelf| shelf.tabs)
            .collect()
    }

    /// The tabs the tab row shows, in order: the window's tabs without the tucked ones, which
    /// tab keys and positions count.
    pub(super) fn strip_row(&self) -> Vec<NativeTabId> {
        let tucked = self.tucked_tabs();
        self.tabs
            .row()
            .into_iter()
            .filter(|id| !tucked.contains(id))
            .collect()
    }

    fn runs_on_away_host(&self, id: NativeTabId, away: &[RemoteHostUnavailable]) -> bool {
        self.tabs
            .session(id)
            .and_then(|tab| tab.session().host())
            .is_some_and(|host| away.iter().any(|unavailable| unavailable.host() == host))
    }

    /// Whether the window has the keyboard focus, so its owner may be reading the shown tab.
    pub const fn set_window_focused(&mut self, focused: bool) {
        self.window_focus = if focused {
            WindowFocus::Here
        } else {
            WindowFocus::Elsewhere
        };
    }

    /// Opens the palette's Hosts page on `host`, which lists its tucked tabs.
    pub fn show_host_tabs(&mut self, host: RemoteHost) {
        self.palette_host_requested = Some(host);
        self.request_palette(PalettePage::Hosts);
    }

    /// Selects `id` as its owner asked, so a tab on an away host stays shown with its card.
    pub(super) fn keep_if_away(&mut self, id: NativeTabId) {
        if self.runs_on_away_host(id, &away_hosts(self.catalog.as_ref())) {
            self.away_tab_kept = Some(id);
        }
    }

    /// Follows the hosts that went away or answered again since `before`, the away hosts of the
    /// catalog replaced, or none for the window's first: the tab a focused window shows stays
    /// when its host goes away, and any other window moves off it.
    pub(super) fn follow_away_hosts(&mut self, before: Option<&[RemoteHost]>) {
        let away = away_hosts(self.catalog.as_ref());
        let unchanged = before.is_some_and(|before| {
            before.len() == away.len()
                && away
                    .iter()
                    .all(|unavailable| before.contains(unavailable.host()))
        });
        if unchanged || (before.is_none() && away.is_empty()) {
            return;
        }
        if let (Some(before), Some(selected)) = (before, self.tabs.selected_in_row())
            && self.window_focus == WindowFocus::Here
            && self.window_visible
            && self.runs_on_away_host(selected, &away)
            && self
                .tabs
                .session(selected)
                .and_then(|tab| tab.session().host())
                .is_some_and(|host| !before.contains(host))
        {
            self.away_tab_kept = Some(selected);
        }
        self.after_selection();
    }

    /// Moves the selection off a tab on an away host that its owner did not ask for, to the
    /// nearest tab the row shows, and forgets the kept tab once it is no longer shown or its host
    /// answers.
    pub(super) fn settle_away_selection(&mut self) {
        let away = away_hosts(self.catalog.as_ref());
        if self.away_tab_kept.is_some_and(|kept| {
            self.tabs.shown_in_row() != Some(kept) || !self.runs_on_away_host(kept, &away)
        }) {
            self.away_tab_kept = None;
        }
        let Some(selected) = self.tabs.selected_in_row() else {
            return;
        };
        if self.away_tab_kept == Some(selected) || !self.runs_on_away_host(selected, &away) {
            return;
        }
        let landing = landing_tab(&self.tabs.row(), selected, |id| {
            !self.runs_on_away_host(id, &away)
        });
        if let Some(landing) = landing {
            self.tabs.select(landing);
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHostConnection, RemoteHostSleepReason, RemoteHostUnavailableCause};

    use super::*;
    use crate::test_fixtures::host;

    fn id(id: u64) -> NativeTabId {
        NativeTabId::for_tests(id)
    }

    fn unavailable(name: &str, cause: RemoteHostUnavailableCause) -> RemoteHostUnavailable {
        RemoteHostUnavailable::new(
            host(name),
            "ssh: connect to host: Connection timed out".to_owned(),
            cause,
            RemoteHostConnection::default(),
        )
    }

    #[test]
    fn each_away_host_shelves_its_tabs_in_tab_order_except_the_shown_one() {
        let (tower, laptop) = (host("tower"), host("laptop"));
        let tabs = [
            (id(1), Some(&tower)),
            (id(2), None),
            (id(3), Some(&laptop)),
            (id(4), Some(&tower)),
            (id(5), Some(&tower)),
        ];
        let away = [
            unavailable("laptop", RemoteHostUnavailableCause::AsleepOrOff),
            unavailable(
                "tower",
                RemoteHostUnavailableCause::WentToSleep {
                    reason: RemoteHostSleepReason::Idle,
                },
            ),
        ];
        let shelved = |shown| -> Vec<(String, Vec<NativeTabId>)> {
            host_shelves(tabs, &away, shown)
                .into_iter()
                .map(|shelf| (shelf.host().to_string(), shelf.tabs))
                .collect()
        };
        assert_eq!(
            shelved(Some(id(2))),
            [
                ("laptop".to_owned(), vec![id(3)]),
                ("tower".to_owned(), vec![id(1), id(4), id(5)])
            ]
        );
        // The shown tab stays in the row, and a host left without a tucked tab has no shelf.
        assert_eq!(
            shelved(Some(id(3))),
            [("tower".to_owned(), vec![id(1), id(4), id(5)])]
        );
        assert_eq!(host_shelves(tabs, &[], Some(id(2))), []);
    }

    #[test]
    fn a_shelf_counts_its_tabs_in_words() {
        let shelf = |tabs: &[u64]| HostShelf {
            unavailable: unavailable("tower", RemoteHostUnavailableCause::AsleepOrOff),
            tabs: tabs.iter().copied().map(id).collect(),
        };
        assert_eq!(shelf(&[1, 2, 3]).label(), "tower, asleep or off, 3 tabs");
        assert_eq!(shelf(&[1]).label(), "tower, asleep or off, 1 tab");
    }

    #[test]
    fn the_window_lands_on_the_nearest_accepted_tab_and_the_following_one_when_two_are_as_near() {
        let row: Vec<_> = (1..=5).map(id).collect();
        let landing = |from: u64, accepted: &[u64]| {
            landing_tab(&row, id(from), |tab| accepted.contains(&tab.get())).map(NativeTabId::get)
        };
        assert_eq!(landing(3, &[1, 2, 4, 5]), Some(4));
        assert_eq!(landing(3, &[1, 2]), Some(2));
        assert_eq!(landing(3, &[1, 5]), Some(5));
        assert_eq!(landing(1, &[1, 4]), Some(4));
        assert_eq!(landing(3, &[3]), None);
        assert_eq!(landing(9, &[1]), None);
    }
}
