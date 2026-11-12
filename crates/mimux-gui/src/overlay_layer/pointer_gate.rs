//! Which pointer events reach their target while a panel shows: a press outside the panel closes
//! it and still reaches what it pressed, so clicking another tab closes a menu and selects the
//! tab, except on a guarded widget, such as the terminal, which takes no pointer input while a
//! panel shows, and on the panel's opener, whose click would open it again. A press that asks for
//! a context menu outside the panel only closes it, so right-clicking a tab closes a menu rather
//! than opening the tab's. The rest of a press that stopped stops too, so its target never sees a
//! release or drag without its press.
//!
//! A press that asks for a context menu on text never reaches the text, whose own menu would be a
//! popup surface: while no panel shows it opens the layer's text menu instead, and within a panel
//! it does nothing.

/// Where a pointer event lands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PointerPlace {
    Panel,
    /// Text within the shown panel, such as a selectable header.
    PanelText,
    /// The widget that opened the panel and toggles it.
    Opener,
    /// A widget that takes no pointer input while a panel shows.
    Guarded,
    /// Selectable or editable text outside any panel, such as a search field.
    Text,
    Elsewhere,
}

impl PointerPlace {
    const fn in_panel(self) -> bool {
        matches!(self, Self::Panel | Self::PanelText)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PointerEventKind {
    Press,
    /// A press that asks for a context menu, as a secondary click does.
    ContextPress,
    /// The release that ends a press.
    Release,
    /// Motion, scrolling, and crossing.
    Other,
}

/// What the layer does with one pointer event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PointerRoute {
    /// Whether the shown panel closes.
    pub(crate) closes: bool,
    /// Whether the event goes on to its target.
    pub(crate) reaches: bool,
    /// Whether the layer's text menu opens for the text pressed.
    pub(crate) opens_text_menu: bool,
}

impl PointerRoute {
    const PASS: Self = Self {
        closes: false,
        reaches: true,
        opens_text_menu: false,
    };
    const STOP: Self = Self {
        closes: false,
        reaches: false,
        opens_text_menu: false,
    };
}

/// Follows one press at a time across a panel closing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct PointerGate {
    /// A press stopped, so the rest of it stops until its release.
    stopping: bool,
}

impl PointerGate {
    /// Routes an event of `kind` at `place` while a panel shows, or none does with `shown` false.
    pub(crate) fn route(
        &mut self,
        shown: bool,
        kind: PointerEventKind,
        place: PointerPlace,
    ) -> PointerRoute {
        if self.stopping {
            if kind == PointerEventKind::Release {
                self.stopping = false;
            }
            return PointerRoute::STOP;
        }
        let route = match (kind, place) {
            (PointerEventKind::ContextPress, PointerPlace::PanelText) => PointerRoute::STOP,
            (PointerEventKind::ContextPress, PointerPlace::Text) if !shown => PointerRoute {
                closes: false,
                reaches: false,
                opens_text_menu: true,
            },
            _ if !shown => PointerRoute::PASS,
            (PointerEventKind::ContextPress, _) if !place.in_panel() => PointerRoute {
                closes: true,
                reaches: false,
                opens_text_menu: false,
            },
            (PointerEventKind::Press | PointerEventKind::ContextPress, _) => PointerRoute {
                closes: !place.in_panel(),
                reaches: !matches!(place, PointerPlace::Guarded | PointerPlace::Opener),
                opens_text_menu: false,
            },
            (_, PointerPlace::Guarded) => PointerRoute::STOP,
            _ => PointerRoute::PASS,
        };
        let pressed = matches!(
            kind,
            PointerEventKind::Press | PointerEventKind::ContextPress
        );
        if pressed && !route.reaches {
            self.stopping = true;
        }
        route
    }
}

#[cfg(test)]
mod tests {
    use super::{PointerEventKind::*, PointerPlace::*, *};

    const PASS: PointerRoute = PointerRoute::PASS;
    const STOP: PointerRoute = PointerRoute::STOP;

    #[test]
    fn a_press_elsewhere_closes_the_panel_and_reaches_its_target() {
        let mut gate = PointerGate::default();
        for place in [Elsewhere, Text] {
            assert_eq!(
                gate.route(true, Press, place),
                PointerRoute {
                    closes: true,
                    reaches: true,
                    opens_text_menu: false,
                },
                "{place:?}"
            );
            assert_eq!(gate.route(false, Release, place), PASS, "{place:?}");
        }
    }

    #[test]
    fn a_press_on_a_guarded_widget_or_the_opener_only_closes_and_its_release_stops_too() {
        for place in [Guarded, Opener] {
            let mut gate = PointerGate::default();
            assert_eq!(
                gate.route(true, Press, place),
                PointerRoute {
                    closes: true,
                    reaches: false,
                    opens_text_menu: false,
                },
                "{place:?}"
            );
            assert_eq!(gate.route(false, Other, place), STOP, "{place:?}");
            assert_eq!(gate.route(false, Release, place), STOP, "{place:?}");
            assert_eq!(gate.route(false, Press, place), PASS, "{place:?}");
        }
    }

    #[test]
    fn events_within_the_panel_reach_it_and_keep_it() {
        let mut gate = PointerGate::default();
        for kind in [Press, Other, Release] {
            assert_eq!(gate.route(true, kind, Panel), PASS, "{kind:?}");
            assert_eq!(gate.route(true, kind, PanelText), PASS, "{kind:?}");
        }
        assert_eq!(gate.route(true, ContextPress, Panel), PASS);
    }

    #[test]
    fn a_guarded_widget_hears_no_motion_or_scrolling_while_a_panel_shows() {
        let mut gate = PointerGate::default();
        assert_eq!(gate.route(true, Other, Guarded), STOP);
        assert_eq!(gate.route(true, Other, Elsewhere), PASS);
        assert_eq!(gate.route(true, Other, Opener), PASS);
        assert_eq!(gate.route(false, Other, Guarded), PASS);
    }

    #[test]
    fn a_context_press_on_text_opens_the_text_menu_in_place_of_the_texts_own() {
        let mut gate = PointerGate::default();
        assert_eq!(
            gate.route(false, ContextPress, Text),
            PointerRoute {
                closes: false,
                reaches: false,
                opens_text_menu: true,
            }
        );
        assert_eq!(gate.route(false, Release, Text), STOP);
    }

    #[test]
    fn a_context_press_on_a_panels_text_does_nothing_and_without_a_panel_passes_elsewhere() {
        let mut gate = PointerGate::default();
        assert_eq!(gate.route(true, ContextPress, PanelText), STOP);
        assert_eq!(gate.route(true, Release, PanelText), STOP);
        assert_eq!(gate.route(false, ContextPress, Elsewhere), PASS);
    }

    #[test]
    fn a_context_press_outside_the_panel_only_closes_it_and_the_rest_of_it_stops_too() {
        for place in [Elsewhere, Text, Guarded, Opener] {
            let mut gate = PointerGate::default();
            assert_eq!(
                gate.route(true, ContextPress, place),
                PointerRoute {
                    closes: true,
                    reaches: false,
                    opens_text_menu: false,
                },
                "{place:?}"
            );
            assert_eq!(gate.route(false, Other, place), STOP, "{place:?}");
            assert_eq!(gate.route(false, Release, place), STOP, "{place:?}");
            assert_eq!(gate.route(false, Press, place), PASS, "{place:?}");
        }
    }
}
