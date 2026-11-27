//! The status card over a tab's terminal while it is not attached: what the card offers, and when
//! Enter performs it instead of reaching the terminal.

use jiff::{Timestamp, Zoned};
use mimux_models::RemoteHostUnavailable;

use super::{TabStop, WindowShell, tabs::NativeTabId};
use crate::tab_terminal::AttachmentState;

/// Whether the desktop shows its clock with 24 or 12 hours.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DesktopClock {
    #[default]
    TwentyFourHour,
    TwelveHour,
}

/// The card of a tab whose host is not answering: its title, and a detail saying when this box
/// last reached the host, on `clock` and in `now`'s time zone, and that the tab reattaches.
#[must_use]
pub fn host_unavailable_card(
    unavailable: &RemoteHostUnavailable,
    now: &Zoned,
    clock: DesktopClock,
) -> (String, String) {
    let host = unavailable.host();
    let title = format!("{host} isn't answering");
    let reattaches = format!("The tab reattaches when {host} answers.");
    let reached = unavailable
        .last_reached()
        .and_then(|reached| Timestamp::from_millisecond(reached.unix_millis()).ok())
        .map(|reached| reached.to_zoned(now.time_zone().clone()));
    let Some(reached) = reached else {
        return (title, reattaches);
    };
    let time = match clock {
        DesktopClock::TwentyFourHour => reached.strftime("%H:%M").to_string(),
        DesktopClock::TwelveHour => reached.strftime("%-I:%M %p").to_string(),
    };
    let when = if reached.date() == now.date() {
        format!("at {time}")
    } else {
        format!("{} at {time}", reached.strftime("%b %-d"))
    };
    (title, format!("Last reached {when}. {reattaches}"))
}

/// What a tab's status card offers; its button and Enter perform it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusCardAction {
    /// Reattaches a disconnected terminal without waiting for its backoff.
    Retry,
    /// Opens a stopped tab's session again.
    Reopen,
}

impl StatusCardAction {
    /// What the card of a tab offers: Reopen once its terminal stopped with `stop`, Retry while its
    /// terminal is disconnected, and nothing while it connects, is attached, or ended without a
    /// stop yet.
    #[must_use]
    pub(super) const fn for_tab(
        stop: Option<&TabStop>,
        attachment: Option<&AttachmentState>,
    ) -> Option<Self> {
        if stop.is_some() {
            return Some(Self::Reopen);
        }
        match attachment {
            Some(AttachmentState::Disconnected { .. }) => Some(Self::Retry),
            Some(
                AttachmentState::Connecting
                | AttachmentState::Paused
                | AttachmentState::Attached
                | AttachmentState::Ended(_),
            )
            | None => None,
        }
    }
}

/// An Enter key going down in the window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnterPress {
    /// Ctrl, Shift, Alt, or Super is held, so the key keeps its keybindings.
    pub modified: bool,
    /// The shown terminal holds the window's keyboard, rather than the palette or another control.
    pub terminal_focused: bool,
}

/// Where an Enter going down goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnterOutcome {
    /// To the action the tab's card offers, as the card's button.
    Perform(NativeTabId, StatusCardAction),
    /// Nowhere: it repeats an Enter that performed a card's action.
    Swallow,
    /// Where it went before: the control holding the keyboard, the keybindings, or the terminal.
    Pass,
}

/// Where the Enter held down went: GTK reports a held key's repeats as presses, which go the same
/// way, so holding Enter performs a card's action at most once and types nothing into the terminal
/// it reopened.
#[derive(Debug, Default)]
pub(super) enum EnterKey {
    #[default]
    Up,
    Passed,
    Performed,
}

impl EnterKey {
    /// Enter went down while the shown tab's card offers `offer`, which a plain Enter on the
    /// terminal performs unless it repeats one still held.
    pub(super) const fn press(
        &mut self,
        press: EnterPress,
        offer: Option<(NativeTabId, StatusCardAction)>,
    ) -> EnterOutcome {
        match self {
            Self::Passed => EnterOutcome::Pass,
            Self::Performed => EnterOutcome::Swallow,
            Self::Up => match offer {
                Some((tab, action)) if !press.modified && press.terminal_focused => {
                    *self = Self::Performed;
                    EnterOutcome::Perform(tab, action)
                }
                Some(_) | None => {
                    *self = Self::Passed;
                    EnterOutcome::Pass
                }
            },
        }
    }

    /// Enter went up, or the window lost the keyboard and with it Enter's release.
    pub(super) const fn release(&mut self) {
        *self = Self::Up;
    }
}

impl WindowShell {
    /// Enter went down: where it goes, which may be the action of the shown tab's status card.
    pub fn press_enter(&mut self, press: EnterPress) -> EnterOutcome {
        let offer = self.shown_status_card_action();
        self.enter_key.press(press, offer)
    }

    /// Enter went up, or the window lost the keyboard and with it Enter's release.
    pub const fn release_enter(&mut self) {
        self.enter_key.release();
    }

    /// The shown tab and the action its status card offers; none while the card offers nothing,
    /// or a picker or the lost-server panel covers it.
    fn shown_status_card_action(&self) -> Option<(NativeTabId, StatusCardAction)> {
        if self.closing
            || self.palette_shown()
            || self.task_picker_shown()
            || self.catalog_editor_shown()
            || self.lost_server_covers()
        {
            return None;
        }
        let id = self.tabs.shown_in_row()?;
        self.status_card_action(id).map(|action| (id, action))
    }

    /// What the status card of tab `id` offers, whether or not it shows.
    pub(super) fn status_card_action(&self, id: NativeTabId) -> Option<StatusCardAction> {
        let runtime = self.terminals.get(&id)?;
        let attachment = runtime
            .terminal
            .as_ref()
            .map(|terminal| terminal.attachment().borrow().clone());
        StatusCardAction::for_tab(runtime.stop.as_ref(), attachment.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Instant};

    use super::*;
    use crate::tab_terminal::{AttachError, TabTerminalEnd};

    const PLAIN: EnterPress = EnterPress {
        modified: false,
        terminal_focused: true,
    };

    #[test]
    fn a_host_that_is_not_answering_is_named_with_when_it_was_last_reached_on_the_desktop_clock() {
        let now: Zoned = "2026-11-27T23:34:00-03:00[America/Sao_Paulo]"
            .parse()
            .unwrap();
        let unavailable = |last_seen: Option<&str>| {
            RemoteHostUnavailable::new(
                mimux_models::RemoteHost::try_new("notebook".to_owned()).unwrap(),
                "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                mimux_models::RemoteHostConnection::try_new(
                    last_seen.map(|time| {
                        mimux_models::RemoteHostTime::from_unix_millis(
                            time.parse::<Timestamp>().unwrap().as_millisecond(),
                        )
                    }),
                    None,
                )
                .unwrap(),
            )
        };
        let today = unavailable(Some("2026-11-27T23:22:00Z"));
        assert_eq!(
            host_unavailable_card(&today, &now, DesktopClock::TwentyFourHour),
            (
                "notebook isn't answering".to_owned(),
                "Last reached at 20:22. The tab reattaches when notebook answers.".to_owned()
            )
        );
        assert_eq!(
            host_unavailable_card(&today, &now, DesktopClock::TwelveHour).1,
            "Last reached at 8:22 PM. The tab reattaches when notebook answers."
        );
        assert_eq!(
            host_unavailable_card(
                &unavailable(Some("2026-11-26T23:22:00Z")),
                &now,
                DesktopClock::TwentyFourHour
            )
            .1,
            "Last reached Nov 26 at 20:22. The tab reattaches when notebook answers."
        );
        assert_eq!(
            host_unavailable_card(&unavailable(None), &now, DesktopClock::TwentyFourHour).1,
            "The tab reattaches when notebook answers."
        );
    }

    #[test]
    fn a_stopped_tab_offers_reopen_and_a_disconnected_one_retry() {
        let disconnected = AttachmentState::Disconnected {
            cause: Arc::new(AttachError::Closed),
            retry_at: Instant::now(),
        };
        let ended = AttachmentState::Ended(TabTerminalEnd::SessionEnded);
        let stopped = TabStop::SessionEnded;
        assert_eq!(
            StatusCardAction::for_tab(Some(&stopped), Some(&ended)),
            Some(StatusCardAction::Reopen)
        );
        assert_eq!(
            StatusCardAction::for_tab(Some(&stopped), None),
            Some(StatusCardAction::Reopen)
        );
        assert_eq!(
            StatusCardAction::for_tab(None, Some(&disconnected)),
            Some(StatusCardAction::Retry)
        );
        for attachment in [
            AttachmentState::Connecting,
            AttachmentState::Attached,
            ended,
        ] {
            assert_eq!(StatusCardAction::for_tab(None, Some(&attachment)), None);
        }
        assert_eq!(StatusCardAction::for_tab(None, None), None);
    }

    #[test]
    fn a_held_enter_performs_once_and_its_repeats_follow_its_first_press() {
        let reopen = Some((NativeTabId::for_tests(1), StatusCardAction::Reopen));
        let performed = EnterOutcome::Perform(NativeTabId::for_tests(1), StatusCardAction::Reopen);
        let mut enter = EnterKey::default();
        assert_eq!(enter.press(PLAIN, reopen), performed);
        // The reopened terminal no longer offers anything; it receives none of the repeats.
        assert_eq!(enter.press(PLAIN, None), EnterOutcome::Swallow);
        enter.release();
        assert_eq!(enter.press(PLAIN, reopen), performed);
        enter.release();

        let modified = EnterPress {
            modified: true,
            ..PLAIN
        };
        let elsewhere = EnterPress {
            terminal_focused: false,
            ..PLAIN
        };
        for press in [PLAIN, modified, elsewhere] {
            let offer = if press == PLAIN { None } else { reopen };
            assert_eq!(enter.press(press, offer), EnterOutcome::Pass, "{press:?}");
            // A card that shows, a modifier released, or the keyboard moved to the terminal while
            // the key stays down leaves its repeats where they went.
            assert_eq!(
                enter.press(PLAIN, reopen),
                EnterOutcome::Pass,
                "a repeat after {press:?}"
            );
            enter.release();
        }
    }
}
