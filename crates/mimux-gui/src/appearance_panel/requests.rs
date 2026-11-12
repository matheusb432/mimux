//! The panel sends one request at a time, preserving order among runnable requests. A waiting
//! request stands in for an earlier one of its kind, and immediate server settings can pass
//! appearance requests held by another preview owner.

use std::collections::VecDeque;

use mimux_models::{TerminalTabTitleMode, ghostty::Appearance};

/// What the window asks its [`AppearanceEditor`](crate::desktop::appearance::AppearanceEditor).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EditorRequest {
    /// Reads the Ghostty configuration's values again.
    Refresh,
    Preview(Appearance),
    /// Previews the draft and keeps it as the saved choices.
    Save(Appearance),
    /// Ends the panel's preview and shows the saved choices.
    Revert,
    TabTitle(TerminalTabTitleMode),
}

/// A request waiting for its turn; a preview or save reads the draft once it is sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Waiting {
    Refresh,
    Preview,
    Save,
    Revert,
    TabTitle(TerminalTabTitleMode),
}

impl Waiting {
    /// Whether the request changes what the windows show, which only the editor that previews
    /// may do.
    pub(super) const fn previews(self) -> bool {
        matches!(self, Self::Preview | Self::Save | Self::Revert)
    }
}

/// The request the editor is answering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum InFlight {
    /// Boxed, so the other requests stay small.
    Save(Box<Appearance>),
    Revert,
    TabTitle(TerminalTabTitleMode),
    /// A request whose answer changes nothing but the panel's error.
    Other,
}

#[derive(Debug, Default)]
pub(super) struct RequestQueue {
    waiting: VecDeque<Waiting>,
    in_flight: Option<InFlight>,
}

impl RequestQueue {
    /// Queues `request`: a waiting save previews too, so a preview joins none; a save replaces
    /// waiting previews; a revert drops waiting previews and saves; and a tab title mode
    /// replaces the one waiting.
    pub(super) fn push(&mut self, request: Waiting) {
        let joins = match request {
            Waiting::Refresh => !self.waits(Waiting::Refresh),
            Waiting::Preview => !self.waits(Waiting::Preview) && !self.waits(Waiting::Save),
            Waiting::Save => {
                self.waiting.retain(|waiting| *waiting != Waiting::Preview);
                !self.waits(Waiting::Save)
            }
            Waiting::Revert => {
                self.waiting.retain(|waiting| {
                    !matches!(waiting, Waiting::Preview | Waiting::Save | Waiting::Revert)
                });
                true
            }
            Waiting::TabTitle(_) => match self
                .waiting
                .iter_mut()
                .find(|waiting| matches!(waiting, Waiting::TabTitle(_)))
            {
                Some(waiting) => {
                    *waiting = request;
                    false
                }
                None => true,
            },
        };
        if joins {
            self.waiting.push_back(request);
        }
    }

    fn waits(&self, request: Waiting) -> bool {
        self.waiting.contains(&request)
    }

    /// The first unheld request, unless one is in flight. Immediate server settings can pass
    /// appearance requests waiting for another preview owner to finish.
    pub(super) fn take_next(&mut self, held: impl Fn(Waiting) -> bool) -> Option<Waiting> {
        if self.in_flight.is_some() {
            return None;
        }
        let position = self.waiting.iter().position(|request| !held(*request))?;
        self.waiting.remove(position)
    }

    pub(super) fn start(&mut self, in_flight: InFlight) {
        self.in_flight = Some(in_flight);
    }

    /// Ends the request in flight and returns it.
    pub(super) const fn finish(&mut self) -> Option<InFlight> {
        self.in_flight.take()
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> Vec<Waiting> {
        self.waiting.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(requests: &[Waiting]) -> RequestQueue {
        let mut queue = RequestQueue::default();
        for request in requests {
            queue.push(*request);
        }
        queue
    }

    #[test]
    fn later_requests_stand_in_for_waiting_ones_of_their_kind() {
        use Waiting::{Preview, Refresh, Revert, Save, TabTitle};
        let name = TabTitle(TerminalTabTitleMode::Name);
        let both = TabTitle(TerminalTabTitleMode::NameAndTerminal);
        for (pushed, waiting) in [
            (vec![Preview, Preview], vec![Preview]),
            (vec![Preview, Save, Preview], vec![Save]),
            (vec![Save, Revert, Preview], vec![Revert, Preview]),
            (vec![Revert, Preview, Revert], vec![Revert]),
            (
                vec![Refresh, name, Preview, both],
                vec![Refresh, both, Preview],
            ),
            (vec![Refresh, Refresh, Save, Save], vec![Refresh, Save]),
        ] {
            assert_eq!(queue(&pushed).waiting(), waiting, "after {pushed:?}");
        }
    }

    #[test]
    fn one_request_runs_at_a_time_and_independent_requests_pass_a_held_preview() {
        let mut queue = queue(&[Waiting::Preview, Waiting::Refresh]);
        assert_eq!(queue.take_next(Waiting::previews), Some(Waiting::Refresh));
        queue.start(InFlight::Other);
        assert_eq!(queue.take_next(|_| false), None);
        assert_eq!(queue.finish(), Some(InFlight::Other));
        assert_eq!(queue.take_next(Waiting::previews), None);
        assert_eq!(queue.take_next(|_| false), Some(Waiting::Preview));
        assert_eq!(queue.take_next(|_| false), None);
    }
}
