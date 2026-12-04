//! The status card over a tab's terminal while it is not attached: what the card offers, and when
//! Enter performs it instead of reaching the terminal.

use jiff::{Timestamp, Zoned};
use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{
    HostSession, ProjectId, REMOTE_HOST_WAKE_DURATION_USUAL, REMOTE_HOST_WAKE_WAIT_MAX, RemoteHost,
    RemoteHostTime, RemoteHostUnavailable, RemoteHostUnavailableCause, RemoteHostWakeProgress,
    RemoteHostWakeRefusal, terminal_catalog::TerminalCatalog,
};

use super::{TabStop, WindowShell, host_shelf::away_hosts, tabs::NativeTabId};
use crate::tab_terminal::{AttachError, AttachmentState};

/// Whether the desktop shows its clock with 24 or 12 hours.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DesktopClock {
    #[default]
    TwentyFourHour,
    TwelveHour,
}

/// The card of a tab whose host is not answering: its title, saying why as far as the serving box
/// can tell, and a detail saying when this box last reached the host, on `clock` and in `now`'s
/// time zone, and that the tab reattaches.
#[must_use]
pub fn host_unavailable_card(
    unavailable: &RemoteHostUnavailable,
    now: &Zoned,
    clock: DesktopClock,
) -> (String, String) {
    let host = unavailable.host();
    let title = host_unavailable_state(unavailable, now, clock);
    let reattaches = format!("The tab reattaches when {host} answers.");
    let dated = (unavailable.cause() == RemoteHostUnavailableCause::AsleepOrOff
        || unavailable.cause().is_announced())
        && unavailable.since().is_some();
    match unavailable
        .last_reached()
        .and_then(|reached| moment(reached, now, clock))
    {
        Some(when) if !dated => (title, format!("Last reached {when}. {reattaches}")),
        Some(_) | None => (title, reattaches),
    }
}

/// The host the card of a tab whose terminal is in `state` names as not answering: while the
/// terminal connects, waits paused, or is disconnected, the server's listing of the tab's host as
/// away, `listed_away`, else for a disconnected terminal the host the server's refusal of its last
/// attempt names. None for an attached or ended terminal, and for one whose host is neither
/// listed away nor named by a refusal.
#[must_use]
pub fn unattached_card_host<'a>(
    state: &'a AttachmentState,
    listed_away: Option<&'a RemoteHostUnavailable>,
) -> Option<&'a RemoteHostUnavailable> {
    match state {
        AttachmentState::Connecting | AttachmentState::Paused => listed_away,
        AttachmentState::Disconnected { cause, .. } => listed_away.or(match cause.as_ref() {
            AttachError::HostUnavailable(refusal) => Some(refusal),
            _ => None,
        }),
        AttachmentState::Attached | AttachmentState::Ended(_) => None,
    }
}

/// Why `unavailable`'s host does not answer, as far as the serving box can tell, such as
/// "tower has been asleep or off since 20:22", on `clock` and in `now`'s time zone.
#[must_use]
pub fn host_unavailable_state(
    unavailable: &RemoteHostUnavailable,
    now: &Zoned,
    clock: DesktopClock,
) -> String {
    let host = unavailable.host();
    match unavailable.cause() {
        RemoteHostUnavailableCause::NotAnswering => format!("{host} isn't answering"),
        RemoteHostUnavailableCause::AsleepOrOff => {
            match unavailable
                .since()
                .and_then(|since| moment(since, now, clock))
            {
                Some(since) => {
                    format!(
                        "{host} has been asleep or off since {}",
                        since.trim_prefix("at ")
                    )
                }
                None => format!("{host} is asleep or off"),
            }
        }
        RemoteHostUnavailableCause::MimuxNotAnswering => {
            format!("{host} is on, but its Mimux isn't answering")
        }
        RemoteHostUnavailableCause::NetworkUnreachable => {
            format!("{host} can't be reached over the network")
        }
        cause @ (RemoteHostUnavailableCause::WentToSleep { .. }
        | RemoteHostUnavailableCause::ShutDown { .. }) => announced_state(
            host.as_ref(),
            cause,
            unavailable
                .since()
                .and_then(|since| moment(since, now, clock)),
        ),
    }
}

/// Work that a host which does not answer refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostRefusedWork {
    FileLoad,
    FolderLoad,
    SessionDeletion,
}

/// What mimux-gui says of `work` refused on `unavailable`'s host: its state, as
/// [`host_unavailable_state`] words it on `clock` and in `now`'s time zone, and what did not
/// happen, such as "tower has been asleep or off since 20:22, so the session wasn't deleted".
#[must_use]
pub fn host_refusal_message(
    unavailable: &RemoteHostUnavailable,
    work: HostRefusedWork,
    now: &Zoned,
    clock: DesktopClock,
) -> String {
    let undone = match work {
        HostRefusedWork::FileLoad => "the file wasn't loaded",
        HostRefusedWork::FolderLoad => "the folder wasn't loaded",
        HostRefusedWork::SessionDeletion => "the session wasn't deleted",
    };
    format!(
        "{}, so {undone}",
        host_unavailable_state(unavailable, now, clock)
    )
}

/// The host a refused request names as not answering, with why as far as the serving box can
/// tell; `None` for another failure.
#[must_use]
pub fn refused_host(error: &mimux_client::RpcError) -> Option<RemoteHostUnavailable> {
    error
        .detail()
        .filter(|_| error.reason() == Some(mimux_wire::pb::ErrorReason::HostUnavailable))
        .and_then(|detail| detail.host_unavailable.clone())
        .and_then(|unavailable| RemoteHostUnavailable::try_from(unavailable).ok())
}

/// What a host announced as it went down, such as "tower went to sleep at 20:22 (idle)", with
/// `when` as [`moment`] says it.
fn announced_state(host: &str, cause: RemoteHostUnavailableCause, when: Option<String>) -> String {
    use mimux_models::{RemoteHostShutdownKind, RemoteHostSleepReason};
    let when = when.map_or_default(|when| format!(" {when}"));
    match cause {
        RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::Idle,
        } => format!("{host} went to sleep{when} (idle)"),
        RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::LidClosed,
        } => format!("{host} went to sleep{when} (lid closed)"),
        RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::Requested | RemoteHostSleepReason::Unknown,
        } => format!("{host} went to sleep{when}"),
        RemoteHostUnavailableCause::ShutDown {
            kind: RemoteHostShutdownKind::Reboot,
        } => format!("{host} began restarting{when}"),
        RemoteHostUnavailableCause::ShutDown {
            kind: RemoteHostShutdownKind::PowerOff | RemoteHostShutdownKind::Unknown,
        } => format!("{host} shut down{when}"),
        RemoteHostUnavailableCause::NotAnswering
        | RemoteHostUnavailableCause::AsleepOrOff
        | RemoteHostUnavailableCause::MimuxNotAnswering
        | RemoteHostUnavailableCause::NetworkUnreachable => format!("{host} isn't answering"),
    }
}

/// Why a host does not answer, in a few words for a list, with `elapsed`, such as "14m", the time
/// since the outage began for the causes that date it: "Asleep or off for 14m", or what the host
/// announced, "Went to sleep 14m ago (idle)".
#[must_use]
pub fn host_unavailable_status(cause: RemoteHostUnavailableCause, elapsed: Option<&str>) -> String {
    use mimux_models::{RemoteHostShutdownKind, RemoteHostSleepReason};
    let ago = elapsed.map_or_default(|elapsed| format!(" {elapsed} ago"));
    match cause {
        RemoteHostUnavailableCause::NotAnswering => "Not answering".to_owned(),
        RemoteHostUnavailableCause::AsleepOrOff => match elapsed {
            Some(elapsed) => format!("Asleep or off for {elapsed}"),
            None => "Asleep or off".to_owned(),
        },
        RemoteHostUnavailableCause::MimuxNotAnswering => "On, Mimux not answering".to_owned(),
        RemoteHostUnavailableCause::NetworkUnreachable => "Unreachable over the network".to_owned(),
        RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::Idle,
        } => format!("Went to sleep{ago} (idle)"),
        RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::LidClosed,
        } => format!("Went to sleep{ago} (lid closed)"),
        RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::Requested | RemoteHostSleepReason::Unknown,
        } => format!("Went to sleep{ago}"),
        RemoteHostUnavailableCause::ShutDown {
            kind: RemoteHostShutdownKind::Reboot,
        } => format!("Began restarting{ago}"),
        RemoteHostUnavailableCause::ShutDown {
            kind: RemoteHostShutdownKind::PowerOff | RemoteHostShutdownKind::Unknown,
        } => format!("Shut down{ago}"),
    }
}

/// How waking `host` goes at `now`, for the Hosts page and a tab's card, such as "Waking tower…
/// usually about 30 s"; a refusal names `waker`, another host that can wake `host`, as
/// [`host_wake_refusal_status`] does.
#[must_use]
pub fn host_wake_status(
    host: &RemoteHost,
    waker: Option<&RemoteHost>,
    progress: RemoteHostWakeProgress,
    now: RemoteHostTime,
) -> String {
    let minutes = REMOTE_HOST_WAKE_WAIT_MAX.as_secs() / 60;
    let minutes = if minutes == 1 {
        "1 minute".to_owned()
    } else {
        format!("{minutes} minutes")
    };
    match progress {
        RemoteHostWakeProgress::Sending => format!("Waking {host}…"),
        RemoteHostWakeProgress::Waiting { .. }
            if progress
                .waited(now)
                .is_some_and(|waited| waited >= REMOTE_HOST_WAKE_DURATION_USUAL) =>
        {
            format!("Still waking {host}… it can take up to {minutes}")
        }
        RemoteHostWakeProgress::Waiting { .. } => format!(
            "Waking {host}… usually about {} s",
            REMOTE_HOST_WAKE_DURATION_USUAL.as_secs()
        ),
        RemoteHostWakeProgress::Answered => format!("{host} is awake"),
        RemoteHostWakeProgress::Refused(refusal) => host_wake_refusal_status(host, waker, refusal),
        RemoteHostWakeProgress::Failed => {
            format!("Couldn't ask this computer's Mimux to wake {host}. Try again.")
        }
        RemoteHostWakeProgress::TimedOut => format!(
            "{host} didn't answer within {minutes}. Check that its network cable is plugged in \
             and that Wake-on-LAN is on."
        ),
    }
}

/// Why this computer's Mimux cannot wake `host`, such as "This computer isn't on tower's home
/// network, so it can't wake it.", naming `waker`, another host that answers and can wake it,
/// when this computer is away from `host`'s home network.
#[must_use]
pub fn host_wake_refusal_status(
    host: &RemoteHost,
    waker: Option<&RemoteHost>,
    refusal: RemoteHostWakeRefusal,
) -> String {
    match refusal {
        RemoteHostWakeRefusal::OtherNetwork => match waker {
            Some(waker) => format!(
                "This computer isn't on {host}'s home network, but {waker} is, so {waker} can \
                 wake it."
            ),
            None => format!("This computer isn't on {host}'s home network, so it can't wake it."),
        },
        RemoteHostWakeRefusal::NetworkUnknown => {
            format!("This computer can't tell which network it's on, so it can't wake {host}.")
        }
        RemoteHostWakeRefusal::Unconfigured => {
            format!("This computer has no Wake-on-LAN setup for {host}.")
        }
    }
}

/// When `time` was, on `clock` and in `now`'s time zone: "at 20:22" today, else "Nov 26 at 20:22".
fn moment(time: RemoteHostTime, now: &Zoned, clock: DesktopClock) -> Option<String> {
    let moment = Timestamp::from_millisecond(time.unix_millis())
        .ok()?
        .to_zoned(now.time_zone().clone());
    let clock_time = match clock {
        DesktopClock::TwentyFourHour => moment.strftime("%H:%M").to_string(),
        DesktopClock::TwelveHour => moment.strftime("%-I:%M %p").to_string(),
    };
    Some(if moment.date() == now.date() {
        format!("at {clock_time}")
    } else {
        format!("{} at {clock_time}", moment.strftime("%b %-d"))
    })
}

/// What the card of a tab on an away host offers beside Retry: the tab's project on this machine,
/// where its owner can go on working.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectHereOffer {
    project: ProjectId,
    project_name: String,
    /// The project's session on this machine.
    session: HostSession,
    /// This machine runs that session, so the offer opens it rather than starting it.
    runs: bool,
}

impl ProjectHereOffer {
    /// The offer for a tab of `project` whose host is away, by the sessions `catalog` lists for the
    /// project on this machine: the running one, else the first, which the offer starts; none
    /// when the catalog lists none.
    #[must_use]
    pub fn new(project: &NativeTabProject, catalog: &TerminalCatalog) -> Option<Self> {
        let mut here = catalog.sessions.iter().filter(|entry| {
            entry.project == project.id && entry.session.host().is_none() && !entry.host_offer
        });
        let first = here.next()?;
        let entry = if first.live {
            first
        } else {
            here.find(|entry| entry.live).unwrap_or(first)
        };
        Some(Self {
            project: project.id.clone(),
            project_name: entry.project_name.to_string(),
            session: entry.session.clone(),
            runs: entry.live,
        })
    }

    /// What the offer's button says on `machine`, this machine's name, such as "Open cove on
    /// gus", or "Start cove on gus" when the project's session does not run there.
    #[must_use]
    pub fn label(&self, machine: &str) -> String {
        let verb = if self.runs { "Open" } else { "Start" };
        format!("{verb} {} on {machine}", self.project_name)
    }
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

    /// What the card of tab `id` offers beside Retry while the tab's host is away: its project on
    /// this machine.
    #[must_use]
    pub fn project_here_offer(&self, id: NativeTabId) -> Option<ProjectHereOffer> {
        self.tab_host_away(id)?;
        let tab = self.tabs.session(id)?;
        ProjectHereOffer::new(&self.current_project(tab)?, self.catalog.as_ref()?)
    }

    /// Why the host of tab `id` is away, as the server lists it, while it is.
    #[must_use]
    pub fn tab_host_away(&self, id: NativeTabId) -> Option<RemoteHostUnavailable> {
        let host = self.tabs.session(id)?.session().host()?;
        away_hosts(self.catalog.as_ref())
            .into_iter()
            .find(|unavailable| unavailable.host() == host)
    }

    /// Shows the project of tab `id`, whose host is away, on this machine: the window's tab of
    /// the project's session here, else that session, attached or started, in a new tab.
    pub fn open_project_here(&mut self, id: NativeTabId) {
        let Some(offer) = self.project_here_offer(id) else {
            return;
        };
        let open = self
            .tabs
            .sessions()
            .iter()
            .find(|tab| *tab.session() == offer.session)
            .map(super::tabs::SessionTab::id);
        match open {
            Some(tab) => self.select(tab),
            None if self.capabilities.keeps_own_sessions() => {
                self.open_project_session(offer.project, None);
            }
            None => self.open_session(offer.session),
        }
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

/// Says that `host` has no checkout of `project`, so a session of it was not created there.
#[must_use]
pub fn project_checkout_missing_message(project: &ProjectId, host: &str) -> String {
    format!("{host} has no checkout of {project}, so the session wasn't created")
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Instant};

    use super::*;
    use crate::tab_terminal::TabTerminalEnd;

    const PLAIN: EnterPress = EnterPress {
        modified: false,
        terminal_focused: true,
    };

    #[test]
    fn work_a_sleeping_host_refused_names_its_state_and_what_did_not_happen() {
        let now: Zoned = "2026-11-27T23:34:00-03:00[America/Sao_Paulo]"
            .parse()
            .unwrap();
        let asleep = RemoteHostUnavailable::new(
            mimux_models::RemoteHost::try_new("tower".to_owned()).unwrap(),
            "Tailscale holds tower as offline".to_owned(),
            RemoteHostUnavailableCause::AsleepOrOff,
            mimux_models::RemoteHostConnection::try_new(
                None,
                None,
                Some(mimux_models::RemoteHostTime::from_unix_millis(
                    "2026-11-27T23:22:00Z"
                        .parse::<Timestamp>()
                        .unwrap()
                        .as_millisecond(),
                )),
            )
            .unwrap(),
        );
        for (work, expected) in [
            (
                HostRefusedWork::FileLoad,
                "tower has been asleep or off since 20:22, so the file wasn't loaded",
            ),
            (
                HostRefusedWork::FolderLoad,
                "tower has been asleep or off since 20:22, so the folder wasn't loaded",
            ),
            (
                HostRefusedWork::SessionDeletion,
                "tower has been asleep or off since 20:22, so the session wasn't deleted",
            ),
        ] {
            assert_eq!(
                host_refusal_message(&asleep, work, &now, DesktopClock::TwentyFourHour),
                expected
            );
        }
    }

    #[test]
    fn a_host_that_is_not_answering_is_named_with_when_it_was_last_reached_on_the_desktop_clock() {
        let now: Zoned = "2026-11-27T23:34:00-03:00[America/Sao_Paulo]"
            .parse()
            .unwrap();
        let unavailable = |last_seen: Option<&str>| {
            RemoteHostUnavailable::new(
                mimux_models::RemoteHost::try_new("notebook".to_owned()).unwrap(),
                "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                mimux_models::RemoteHostUnavailableCause::NotAnswering,
                mimux_models::RemoteHostConnection::try_new(
                    last_seen.map(|time| {
                        mimux_models::RemoteHostTime::from_unix_millis(
                            time.parse::<Timestamp>().unwrap().as_millisecond(),
                        )
                    }),
                    None,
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
    fn a_hosts_card_says_why_it_does_not_answer_and_dates_a_sleep_on_the_desktop_clock() {
        use mimux_models::RemoteHostUnavailableCause;
        let now: Zoned = "2026-11-27T23:34:00-03:00[America/Sao_Paulo]"
            .parse()
            .unwrap();
        let time = |text: &str| {
            mimux_models::RemoteHostTime::from_unix_millis(
                text.parse::<Timestamp>().unwrap().as_millisecond(),
            )
        };
        let unavailable = |cause, since: Option<&str>| {
            RemoteHostUnavailable::new(
                mimux_models::RemoteHost::try_new("notebook".to_owned()).unwrap(),
                "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                cause,
                mimux_models::RemoteHostConnection::try_new(
                    Some(time("2026-11-27T23:20:00Z")),
                    Some(time("2026-11-27T23:30:00Z")),
                    since.map(time),
                )
                .unwrap(),
            )
        };
        let card =
            |cause, since, clock| host_unavailable_card(&unavailable(cause, since), &now, clock);
        assert_eq!(
            card(
                RemoteHostUnavailableCause::AsleepOrOff,
                Some("2026-11-27T23:22:00Z"),
                DesktopClock::TwentyFourHour
            ),
            (
                "notebook has been asleep or off since 20:22".to_owned(),
                "The tab reattaches when notebook answers.".to_owned()
            )
        );
        assert_eq!(
            card(
                RemoteHostUnavailableCause::AsleepOrOff,
                Some("2026-11-27T23:22:00Z"),
                DesktopClock::TwelveHour
            )
            .0,
            "notebook has been asleep or off since 8:22 PM"
        );
        assert_eq!(
            card(
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                DesktopClock::TwentyFourHour
            ),
            (
                "notebook is asleep or off".to_owned(),
                "Last reached at 20:20. The tab reattaches when notebook answers.".to_owned()
            )
        );
        assert_eq!(
            card(
                RemoteHostUnavailableCause::MimuxNotAnswering,
                None,
                DesktopClock::TwentyFourHour
            )
            .0,
            "notebook is on, but its Mimux isn't answering"
        );

        assert_eq!(
            card(
                RemoteHostUnavailableCause::NetworkUnreachable,
                None,
                DesktopClock::TwentyFourHour
            )
            .0,
            "notebook can't be reached over the network"
        );
    }

    #[test]
    fn a_hosts_card_says_what_it_announced_and_when() {
        use mimux_models::RemoteHostUnavailableCause;
        let now: Zoned = "2026-11-27T23:34:00-03:00[America/Sao_Paulo]"
            .parse()
            .unwrap();
        let time = |text: &str| {
            mimux_models::RemoteHostTime::from_unix_millis(
                text.parse::<Timestamp>().unwrap().as_millisecond(),
            )
        };
        let unavailable = |cause, since: Option<&str>| {
            RemoteHostUnavailable::new(
                mimux_models::RemoteHost::try_new("notebook".to_owned()).unwrap(),
                "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                cause,
                mimux_models::RemoteHostConnection::try_new(
                    Some(time("2026-11-27T23:20:00Z")),
                    Some(time("2026-11-27T23:30:00Z")),
                    since.map(time),
                )
                .unwrap(),
            )
        };
        let card =
            |cause, since, clock| host_unavailable_card(&unavailable(cause, since), &now, clock);
        for (cause, title) in [
            (
                RemoteHostUnavailableCause::WentToSleep {
                    reason: mimux_models::RemoteHostSleepReason::Idle,
                },
                "notebook went to sleep at 20:22 (idle)",
            ),
            (
                RemoteHostUnavailableCause::WentToSleep {
                    reason: mimux_models::RemoteHostSleepReason::LidClosed,
                },
                "notebook went to sleep at 20:22 (lid closed)",
            ),
            (
                RemoteHostUnavailableCause::WentToSleep {
                    reason: mimux_models::RemoteHostSleepReason::Requested,
                },
                "notebook went to sleep at 20:22",
            ),
            (
                RemoteHostUnavailableCause::ShutDown {
                    kind: mimux_models::RemoteHostShutdownKind::PowerOff,
                },
                "notebook shut down at 20:22",
            ),
            (
                RemoteHostUnavailableCause::ShutDown {
                    kind: mimux_models::RemoteHostShutdownKind::Reboot,
                },
                "notebook began restarting at 20:22",
            ),
        ] {
            assert_eq!(
                card(
                    cause,
                    Some("2026-11-27T23:22:00Z"),
                    DesktopClock::TwentyFourHour
                ),
                (
                    title.to_owned(),
                    "The tab reattaches when notebook answers.".to_owned()
                ),
                "an announcement dates the outage, so the card leaves out the last contact"
            );
        }
        let slept_the_day_before = RemoteHostUnavailable::new(
            mimux_models::RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "notebook announced it is going to sleep".to_owned(),
            RemoteHostUnavailableCause::WentToSleep {
                reason: mimux_models::RemoteHostSleepReason::Idle,
            },
            mimux_models::RemoteHostConnection::try_new(
                None,
                None,
                Some(time("2026-11-26T09:15:00Z")),
            )
            .unwrap(),
        );
        assert_eq!(
            host_unavailable_card(&slept_the_day_before, &now, DesktopClock::TwelveHour).0,
            "notebook went to sleep Nov 26 at 6:15 AM (idle)"
        );
    }

    #[test]
    fn an_unattached_tabs_card_names_its_host_as_listed_away_before_a_refusal() {
        use mimux_models::{RemoteHostConnection, RemoteHostSleepReason};
        let unavailable = |cause| {
            RemoteHostUnavailable::new(
                RemoteHost::try_new("notebook".to_owned()).unwrap(),
                "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                cause,
                RemoteHostConnection::default(),
            )
        };
        let listed = unavailable(RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::Idle,
        });
        let disconnected = |cause| AttachmentState::Disconnected {
            cause: Arc::new(cause),
            retry_at: Instant::now(),
        };
        let dropped = disconnected(AttachError::Closed);
        let refused = disconnected(AttachError::from(unavailable(
            RemoteHostUnavailableCause::NotAnswering,
        )));
        assert_eq!(
            unattached_card_host(&dropped, Some(&listed)),
            Some(&listed),
            "a stream that dropped as its host went to sleep"
        );
        assert_eq!(unattached_card_host(&refused, Some(&listed)), Some(&listed));
        assert_eq!(
            unattached_card_host(&refused, None).map(RemoteHostUnavailable::cause),
            Some(RemoteHostUnavailableCause::NotAnswering)
        );
        assert_eq!(unattached_card_host(&dropped, None), None);
        for waiting in [AttachmentState::Paused, AttachmentState::Connecting] {
            assert_eq!(
                unattached_card_host(&waiting, Some(&listed)),
                Some(&listed),
                "a terminal shown after its tab stayed hidden waits while its host sleeps"
            );
            assert_eq!(
                unattached_card_host(&waiting, None),
                None,
                "and connects again once its host answers"
            );
        }
        assert_eq!(
            unattached_card_host(&AttachmentState::Attached, Some(&listed)),
            None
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
