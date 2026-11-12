//! The quake's host edge, after the MUX-0360 pick: a band down the window's inner edge, the start
//! edge of a quake docked to the right, while the shown tab's session runs on another host. It
//! takes that host's monogram tint and lies over the terminal and the tab row from the window's
//! top to its bottom, so the terminal keeps its columns.

use gtk4::prelude::*;
use mimux_gui::window_shell::{
    host_monogram::{HostMonograms, HostTint},
    row::TabRowKey,
};

use crate::{widget_parts::set_host_tint, window_role::WindowRole};

/// The band's color: its host's monogram tint, or the untinted monogram's color for a host the
/// configuration does not list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct HostEdge {
    tint: Option<HostTint>,
}

impl HostEdge {
    /// The band `role` draws while it shows the tab `shown`: only the quake draws one, for a
    /// session on another host.
    pub(crate) fn for_shown_tab(
        role: WindowRole,
        shown: Option<&TabRowKey>,
        monograms: &HostMonograms,
    ) -> Option<Self> {
        match role {
            WindowRole::Quake => {}
            WindowRole::Main | WindowRole::Ask => return None,
        }
        let Some(TabRowKey::Session(session)) = shown else {
            return None;
        };
        let host = session.host()?;
        Some(Self {
            tint: monograms.monogram(host.as_ref()).tint,
        })
    }
}

/// The band, for an overlay over the whole window beneath its panels; hidden until
/// [`Self::show`] gives it a [`HostEdge`].
pub(crate) struct HostEdgeBand {
    band: gtk4::Box,
}

impl HostEdgeBand {
    pub(crate) fn new() -> Self {
        let band = gtk4::Box::builder()
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Fill)
            .can_target(false)
            .visible(false)
            .css_classes(["host-edge"])
            .build();
        Self { band }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.band
    }

    pub(crate) fn show(&self, edge: Option<HostEdge>) {
        if let Some(edge) = edge {
            set_host_tint(&self.band, edge.tint);
        }
        self.band.set_visible(edge.is_some());
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, RemoteHost, SessionName};

    use super::*;

    fn monograms() -> HostMonograms {
        HostMonograms::new(
            "tower".to_owned(),
            vec!["laptop".to_owned(), "studio".to_owned()],
        )
    }

    fn local(name: &str) -> TabRowKey {
        TabRowKey::Session(HostSession::local(
            SessionName::try_new(name.to_owned()).unwrap(),
        ))
    }

    fn remote(host: &str, name: &str) -> TabRowKey {
        TabRowKey::Session(HostSession::remote(
            RemoteHost::try_new(host.to_owned()).unwrap(),
            SessionName::try_new(name.to_owned()).unwrap(),
        ))
    }

    fn tint(index: u8) -> Option<HostTint> {
        HostTint::all().find(|tint| tint.index() == index)
    }

    #[test]
    fn only_the_quake_edges_a_tab_on_another_host() {
        let shown = remote("laptop", "ember");
        assert_eq!(
            HostEdge::for_shown_tab(WindowRole::Quake, Some(&shown), &monograms()),
            Some(HostEdge { tint: tint(0) })
        );
        for role in [WindowRole::Main, WindowRole::Ask] {
            assert_eq!(
                HostEdge::for_shown_tab(role, Some(&shown), &monograms()),
                None,
                "{role:?}"
            );
        }
    }

    #[test]
    fn the_quake_draws_no_edge_for_a_local_tab_the_settings_tab_or_no_tab() {
        for shown in [Some(local("ember")), Some(TabRowKey::Settings), None] {
            assert_eq!(
                HostEdge::for_shown_tab(WindowRole::Quake, shown.as_ref(), &monograms()),
                None,
                "{shown:?}"
            );
        }
    }

    #[test]
    fn the_edge_takes_the_shown_hosts_tint_and_an_unlisted_host_none() {
        let edge = |host| {
            HostEdge::for_shown_tab(
                WindowRole::Quake,
                Some(&remote(host, "ember")),
                &monograms(),
            )
        };
        assert_eq!(edge("studio"), Some(HostEdge { tint: tint(1) }));
        assert_eq!(edge("retired"), Some(HostEdge { tint: None }));
    }
}
