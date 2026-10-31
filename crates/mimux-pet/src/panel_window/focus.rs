//! Keyboard focus for a panel the user opened with a click on Clawd. A window manager may still be
//! managing the window when the first request arrives, so the panel asks again until it first has
//! focus, a bounded number of times.

const FOCUS_ATTEMPT_COUNT_MAX: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Hidden,
    /// Shown; the first focus change reports that the window mapped.
    WaitingForMap,
    Requesting {
        attempt_count_remaining: u8,
    },
    Settled,
}

/// What a focus change means to the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusChange {
    Gained,
    /// The panel had focus and lost it, as when the user clicks elsewhere.
    Lost,
    Ignored,
}

#[derive(Clone, Copy, Debug)]
pub struct PanelFocus {
    request: Request,
    has_had_focus: bool,
}

impl PanelFocus {
    pub const fn new() -> Self {
        Self {
            request: Request::Hidden,
            has_had_focus: false,
        }
    }

    /// The window is about to map.
    pub fn show(&mut self) {
        self.request = Request::WaitingForMap;
    }

    pub fn change(&mut self, is_focused: bool) -> FocusChange {
        self.request = match (self.request, is_focused) {
            (Request::Hidden, _) => return FocusChange::Ignored,
            (_, true) => Request::Settled,
            (Request::WaitingForMap, false) => Request::Requesting {
                attempt_count_remaining: FOCUS_ATTEMPT_COUNT_MAX,
            },
            (request, false) => request,
        };
        match (is_focused, self.has_had_focus) {
            (true, _) => {
                self.has_had_focus = true;
                FocusChange::Gained
            }
            (false, true) => FocusChange::Lost,
            (false, false) => FocusChange::Ignored,
        }
    }

    /// Whether to ask the window manager for focus now; each yes spends one attempt.
    pub fn take_request(&mut self) -> bool {
        let Request::Requesting {
            attempt_count_remaining,
        } = self.request
        else {
            return false;
        };
        self.request = match attempt_count_remaining.checked_sub(1) {
            Some(0) | None => Request::Settled,
            Some(attempt_count_remaining) => Request::Requesting {
                attempt_count_remaining,
            },
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_panel_ignores_focus_and_never_requests_it() {
        let mut focus = PanelFocus::new();

        assert_eq!(focus.change(true), FocusChange::Ignored);
        assert_eq!(focus.change(false), FocusChange::Ignored);
        assert!(!focus.take_request());
    }

    #[test]
    fn mapping_without_focus_requests_it_a_bounded_number_of_times() {
        let mut focus = PanelFocus::new();
        focus.show();

        assert_eq!(focus.change(false), FocusChange::Ignored);
        let request_count = std::iter::from_fn(|| focus.take_request().then_some(()))
            .take(100)
            .count();

        assert_eq!(request_count, usize::from(FOCUS_ATTEMPT_COUNT_MAX));
    }

    #[test]
    fn gaining_focus_stops_the_requests() {
        let mut focus = PanelFocus::new();
        focus.show();
        focus.change(false);

        assert_eq!(focus.change(true), FocusChange::Gained);
        assert!(!focus.take_request());
    }

    #[test]
    fn only_a_panel_that_had_focus_can_lose_it() {
        let mut focus = PanelFocus::new();
        focus.show();

        assert_eq!(focus.change(false), FocusChange::Ignored);
        focus.change(true);
        assert_eq!(focus.change(false), FocusChange::Lost);
    }
}
