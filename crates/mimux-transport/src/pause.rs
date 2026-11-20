//! When a hidden terminal stream should detach.
//!
//! A stream out of view keeps its attachment, and on a shown page its program's output. These
//! grace periods keep quick tab switches and app switches on the same stream while releasing
//! streams that stay hidden.

use crate::Millis;

/// How long a session may stay out of view before its stream detaches.
pub const TAB_HIDDEN_GRACE_MS: Millis = 30_000;
/// How long the whole page may stay hidden before every stream detaches.
pub const PAGE_HIDDEN_GRACE_MS: Millis = 20_000;

/// What the client wants from a session's stream.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum StreamDemand {
    /// The session is on screen: keep the stream and reconnect it after a loss.
    #[default]
    Shown,
    /// The session is out of view within its grace period: keep a live stream, but do not
    /// reconnect a lost one until the session is shown again.
    Retained,
    /// The session stayed out of view past its grace period: detach the stream.
    Released,
}

/// Tracks since when a session's tab and its page have been hidden.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamVisibility {
    tab_hidden_since: Option<Millis>,
    page_hidden_since: Option<Millis>,
}

impl StreamVisibility {
    #[must_use]
    pub fn new(tab_shown: bool, page_shown: bool, now: Millis) -> Self {
        Self {
            tab_hidden_since: (!tab_shown).then_some(now),
            page_hidden_since: (!page_shown).then_some(now),
        }
    }

    /// Records the tab's visibility; a tab that stays hidden keeps its original start.
    pub fn set_tab_shown(&mut self, shown: bool, now: Millis) {
        self.tab_hidden_since = hidden_since(self.tab_hidden_since, shown, now);
    }

    /// Records the page's visibility; a page that stays hidden keeps its original start.
    pub fn set_page_shown(&mut self, shown: bool, now: Millis) {
        self.page_hidden_since = hidden_since(self.page_hidden_since, shown, now);
    }

    /// The moment the stream detaches if nothing is shown again, or `None` while it is shown.
    #[must_use]
    pub fn release_at(&self) -> Option<Millis> {
        let tab = self
            .tab_hidden_since
            .map(|since| since.saturating_add(TAB_HIDDEN_GRACE_MS));
        let page = self
            .page_hidden_since
            .map(|since| since.saturating_add(PAGE_HIDDEN_GRACE_MS));
        tab.into_iter().chain(page).min()
    }

    #[must_use]
    pub fn demand(&self, now: Millis) -> StreamDemand {
        match self.release_at() {
            None => StreamDemand::Shown,
            Some(at) if now >= at => StreamDemand::Released,
            Some(_) => StreamDemand::Retained,
        }
    }
}

fn hidden_since(since: Option<Millis>, shown: bool, now: Millis) -> Option<Millis> {
    if shown { None } else { since.or(Some(now)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shown_session_keeps_its_stream() {
        let visibility = StreamVisibility::new(true, true, 0);

        assert_eq!(visibility.release_at(), None);
        assert_eq!(visibility.demand(u64::MAX), StreamDemand::Shown);
    }

    #[test]
    fn a_hidden_tab_releases_its_stream_after_its_grace_period() {
        let mut visibility = StreamVisibility::new(true, true, 0);
        visibility.set_tab_shown(false, 1_000);
        visibility.set_tab_shown(false, 20_000);

        assert_eq!(
            visibility.demand(1_000 + TAB_HIDDEN_GRACE_MS - 1),
            StreamDemand::Retained
        );
        assert_eq!(
            visibility.demand(1_000 + TAB_HIDDEN_GRACE_MS),
            StreamDemand::Released
        );
    }

    #[test]
    fn a_hidden_page_releases_every_stream_by_the_earlier_grace_period() {
        let mut active = StreamVisibility::new(true, true, 0);
        let mut recent = StreamVisibility::new(false, true, 4_000);
        let mut background = StreamVisibility::new(false, true, 0);
        for visibility in [&mut active, &mut recent, &mut background] {
            visibility.set_page_shown(false, 15_000);
        }

        assert_eq!(active.release_at(), Some(15_000 + PAGE_HIDDEN_GRACE_MS));
        assert_eq!(recent.release_at(), Some(4_000 + TAB_HIDDEN_GRACE_MS));
        assert_eq!(background.release_at(), Some(TAB_HIDDEN_GRACE_MS));
    }

    #[test]
    fn showing_the_session_again_restarts_its_grace_period() {
        let mut visibility = StreamVisibility::new(false, false, 0);
        visibility.set_page_shown(true, 10_000);
        visibility.set_tab_shown(true, 10_000);
        assert_eq!(visibility.demand(60_000), StreamDemand::Shown);

        visibility.set_tab_shown(false, 60_000);
        assert_eq!(
            visibility.demand(60_000 + TAB_HIDDEN_GRACE_MS - 1),
            StreamDemand::Retained
        );
    }

    #[test]
    fn a_session_mounted_out_of_view_counts_its_grace_from_the_mount() {
        let visibility = StreamVisibility::new(false, true, 7);

        assert_eq!(visibility.release_at(), Some(7 + TAB_HIDDEN_GRACE_MS));
    }
}
