//! Where the workspace lands when the session it would show runs on an away host, and the
//! sessions the user opened on purpose there.

use std::{collections::HashSet, time::Duration};

use leptos::prelude::*;
use leptos_router::NavigateOptions;
use mimux_models::HostSession;

use super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    terminal_model::{away_hosts::AwayHosts, terminal_tabs::TerminalRail},
    terminal_rail::terminal_rail_reader,
    terminal_state::{TerminalLastInput, TerminalSessionsContext},
};
use crate::{
    app::application_navigation::TerminalNavigation,
    shared::{
        foreground::{ForegroundContext, now_ms},
        unsaved_changes::use_guarded_navigate,
    },
    views::projects::api::query::use_list_projects,
};

/// How recent input into a terminal keeps it shown when its host goes away, as a sign that the
/// user is reading or working in it.
pub(crate) const HOST_AWAY_INPUT_RECENT_DURATION_MAX: Duration = Duration::from_mins(1);

/// What asks where the workspace lands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HostAwayLandingTrigger {
    /// The app launched or resumed onto the target, the first session this page shows.
    Launch,
    /// The workspace switched to the target, as closing the tab before it does.
    Switched,
    /// The page became visible again while showing the target.
    PageShown,
    /// The target's host went away while the page showed it.
    HostWentAway,
    /// The target's terminal was refused because its host is away, as when the saved host
    /// listing still held the host as answering.
    AwayRefusal,
}

/// What the workspace was about to show, and what the user did with it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HostAwayLandingSituation<'a> {
    pub(crate) target: &'a HostSession,
    pub(crate) rail: &'a TerminalRail,
    pub(crate) away: &'a AwayHosts,
    pub(crate) trigger: HostAwayLandingTrigger,
    /// How long ago the user last typed or touched the target's terminal, or `None` when they
    /// have not during this page's life.
    pub(crate) input_since: Option<Duration>,
    /// Whether the user opened the target on purpose while its host was away, during this
    /// page's life.
    pub(crate) opened_on_purpose: bool,
}

/// Where the workspace lands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum HostAwayLanding {
    /// Keep showing the target, which shows the away panel while its host is away.
    Stay,
    /// Show this session, which runs on a host that answers.
    Move(HostSession),
    Home,
}

/// Decides where the workspace lands: on the target unless its host is away and the user neither
/// opened it on purpose nor, when its host went away or refused it while shown, gave it input
/// within [`HOST_AWAY_INPUT_RECENT_DURATION_MAX`]; otherwise on the same project's open session
/// on a host that answers, else the nearest open tab in rail order, else Home.
pub(crate) fn host_away_landing(situation: HostAwayLandingSituation<'_>) -> HostAwayLanding {
    let HostAwayLandingSituation {
        target,
        rail,
        away,
        trigger,
        input_since,
        opened_on_purpose,
    } = situation;
    let input_recent =
        input_since.is_some_and(|since| since <= HOST_AWAY_INPUT_RECENT_DURATION_MAX);
    let stays = match trigger {
        HostAwayLandingTrigger::Launch
        | HostAwayLandingTrigger::Switched
        | HostAwayLandingTrigger::PageShown => false,
        HostAwayLandingTrigger::HostWentAway | HostAwayLandingTrigger::AwayRefusal => input_recent,
    };
    if !away.runs(target) || opened_on_purpose || stays {
        return HostAwayLanding::Stay;
    }
    let place = rail_place(rail, target);
    let same_project = place.project_id.and_then(|project_id| {
        rail.tabs
            .iter()
            .find(|tab| tab.is_open && tab.project_id.as_ref() == Some(project_id))
    });
    // A tie goes to the right, as closing a tab does.
    let nearest = || {
        (0..rail.tabs.len()).find_map(|step| {
            let right = rail.tabs.get(place.right_start + step);
            let left = place
                .left_end
                .checked_sub(step + 1)
                .and_then(|index| rail.tabs.get(index));
            right
                .filter(|tab| tab.is_open)
                .or(left.filter(|tab| tab.is_open))
        })
    };
    same_project
        .or_else(nearest)
        .map_or(HostAwayLanding::Home, |tab| {
            HostAwayLanding::Move(tab.activation_name.clone())
        })
}

/// Where the target sits in the rail: the shown tabs before `left_end` lie to its left and those
/// from `right_start` to its right, which leaves out a shown tab that lists it.
struct RailPlace<'a> {
    project_id: Option<&'a mimux_models::ProjectId>,
    left_end: usize,
    right_start: usize,
}

fn rail_place<'a>(rail: &'a TerminalRail, target: &HostSession) -> RailPlace<'a> {
    if let Some((index, tab)) = rail
        .tabs
        .iter()
        .enumerate()
        .find(|(_, tab)| tab.away_session_names.contains(target))
    {
        return RailPlace {
            project_id: tab.project_id.as_ref(),
            left_end: index,
            right_start: index + 1,
        };
    }
    rail.shelves
        .iter()
        .flat_map(|shelf| &shelf.tabs)
        .find(|tab| tab.session_names.contains(target))
        .map_or(
            RailPlace {
                project_id: None,
                left_end: rail.tabs.len(),
                right_start: rail.tabs.len(),
            },
            |tab| RailPlace {
                project_id: tab.project_id.as_ref(),
                left_end: tab.rail_place,
                right_start: tab.rail_place,
            },
        )
}

/// What the landing watches of the session the workspace shows.
#[derive(Clone, Debug, Eq, PartialEq)]
struct HostAwayLandingWatch {
    target: HostSession,
    /// Whether the host listing holds the target's host as away.
    away: bool,
    /// Whether the target's terminal was refused because its host is away.
    refused_away: bool,
    page_visible: bool,
}

/// What asks where the workspace lands as it goes from showing `previous` to `current`, the first
/// session this page's workspace shows having no `previous`. A hidden page decides nothing.
fn host_away_landing_trigger(
    previous: Option<&HostAwayLandingWatch>,
    current: &HostAwayLandingWatch,
) -> Option<HostAwayLandingTrigger> {
    if !current.page_visible {
        return None;
    }
    let Some(previous) = previous else {
        return Some(HostAwayLandingTrigger::Launch);
    };
    if previous.target != current.target {
        Some(HostAwayLandingTrigger::Switched)
    } else if !previous.page_visible {
        Some(HostAwayLandingTrigger::PageShown)
    } else if (current.away || current.refused_away) && !(previous.away || previous.refused_away) {
        // The first word that the host is away lands the session; later words agree with it.
        Some(if current.away {
            HostAwayLandingTrigger::HostWentAway
        } else {
            HostAwayLandingTrigger::AwayRefusal
        })
    } else {
        None
    }
}

/// Moves the workspace off the session it shows when [`host_away_landing`] says to, once the
/// projects that build the rail are known: switching as `navigation` does, or in place at launch.
pub(in crate::views::terminal) fn follow_host_away_landing(
    shown: Memo<bool>,
    navigation: TerminalNavigation,
    launch_navigation: TerminalNavigation,
    last_input: TerminalLastInput,
) {
    let terminal = expect_context::<TerminalSessionsContext>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let foreground = expect_context::<ForegroundContext>();
    let opened_on_purpose = expect_context::<AwaySessionsOpenedOnPurpose>();
    let redirects = expect_context::<HostAwayRedirects>();
    let projects = use_list_projects();
    let read_rail = terminal_rail_reader();
    let navigate = use_guarded_navigate();
    let watched = StoredValue::new(None::<HostAwayLandingWatch>);
    Effect::new(move |_| {
        if projects.get().is_none() {
            return;
        }
        let Some(target) = terminal.active_terminal.get().filter(|_| shown.get()) else {
            return;
        };
        let listed_away = available.away_hosts();
        let refusal = terminal.sessions.with(|sessions| {
            sessions
                .find(&target)
                .and_then(|session| session.away_refusal().cloned())
        });
        let current = HostAwayLandingWatch {
            away: listed_away.runs(&target),
            refused_away: refusal.is_some(),
            page_visible: foreground.is_visible(),
            target: target.clone(),
        };
        let previous = watched.get_value();
        watched.set_value(Some(current.clone()));
        let Some(trigger) = host_away_landing_trigger(previous.as_ref(), &current) else {
            return;
        };
        let away = match &refusal {
            Some(refusal) => listed_away.with_refusal(refusal),
            None => listed_away,
        };
        let rail = untrack(|| read_rail(&away));
        let landing = host_away_landing(HostAwayLandingSituation {
            target: &target,
            rail: &rail,
            away: &away,
            trigger,
            input_since: last_input.since(&target, now_ms()),
            opened_on_purpose: opened_on_purpose.contains_untracked(&target),
        });
        let in_place = trigger == HostAwayLandingTrigger::Launch;
        match landing {
            HostAwayLanding::Stay => {}
            HostAwayLanding::Move(session) => {
                redirects.record(HostAwayRedirect::Session(session.clone()));
                if in_place {
                    launch_navigation.terminal(session);
                } else {
                    navigation.terminal(session);
                }
            }
            HostAwayLanding::Home => {
                redirects.record(HostAwayRedirect::Home);
                if in_place {
                    navigate(
                        "/",
                        NavigateOptions {
                            replace: true,
                            ..NavigateOptions::default()
                        },
                    );
                } else {
                    navigation.picker();
                }
            }
        }
    });
}

/// Where the workspace moved on its own, off a session on an away host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum HostAwayRedirect {
    Session(HostSession),
    Home,
}

/// The redirect the workspace last made off an away host, until the saved resume location takes
/// it, so the next launch returns to the session the redirect left once its host answers.
#[derive(Clone, Copy)]
pub(crate) struct HostAwayRedirects(StoredValue<Option<HostAwayRedirect>>);

impl HostAwayRedirects {
    pub(crate) fn provide() {
        provide_context(Self(StoredValue::new(None)));
    }

    fn record(self, redirect: HostAwayRedirect) {
        self.0.set_value(Some(redirect));
    }

    /// The redirect made since the last call, if any.
    pub(crate) fn take(self) -> Option<HostAwayRedirect> {
        self.0.try_update_value(Option::take).flatten()
    }
}

/// The sessions the user opened on purpose while their host was away, from the host's shelf or a
/// tab's chips, during this page's life. Opening a session another way forgets none of them.
#[derive(Clone, Copy)]
pub(crate) struct AwaySessionsOpenedOnPurpose(RwSignal<HashSet<HostSession>>);

impl AwaySessionsOpenedOnPurpose {
    pub(crate) fn provide() {
        provide_context(Self(RwSignal::new(HashSet::new())));
    }

    /// Records that the user chose to open `session` while its host is away.
    pub(crate) fn record(self, session: HostSession) {
        if !self.0.with_untracked(|opened| opened.contains(&session)) {
            self.0.update(|opened| {
                opened.insert(session);
            });
        }
    }

    pub(crate) fn contains_untracked(self, session: &HostSession) -> bool {
        self.0.with_untracked(|opened| opened.contains(session))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mimux_models::{
        GatewayMachine, ProfileProject, Project, ProjectColor, ProjectId, ProjectMuxSessionName,
        ProjectName, ProjectPath, ProjectStatus, RemoteHost, RemoteHostConnection,
        RemoteHostListing, RemoteHostSessions, RemoteHostUnavailableCause, SessionName,
    };

    use super::*;
    use crate::views::terminal::terminal_model::terminal_tabs::{
        TerminalRailSources, terminal_rail,
    };

    fn local(value: &str) -> HostSession {
        HostSession::local(SessionName::try_new(value.to_owned()).unwrap())
    }

    fn on_tower(value: &str) -> HostSession {
        HostSession::remote(
            RemoteHost::try_new("tower".to_owned()).unwrap(),
            SessionName::try_new(value.to_owned()).unwrap(),
        )
    }

    fn tower_asleep() -> AwayHosts {
        AwayHosts::from_remote_hosts(&[RemoteHostSessions {
            host: RemoteHost::try_new("tower".to_owned()).unwrap(),
            listing: RemoteHostListing::Unreachable {
                reason: "timed out".to_owned(),
                cause: RemoteHostUnavailableCause::AsleepOrOff,
                last_known_sessions: Vec::new(),
            },
            connection: RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }])
    }

    fn project(id: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(id.to_ascii_lowercase()).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Active,
        )
    }

    /// The rail while tower is asleep, with `profile`'s projects among AA, BB, CC, and DD.
    fn rail_while_tower_sleeps(profile: &[&str], open: &[HostSession]) -> TerminalRail {
        let profile = profile
            .iter()
            .map(|id| ProfileProject::new(ProjectId::try_new((*id).to_owned()).unwrap()))
            .collect::<Vec<_>>();
        terminal_rail(&TerminalRailSources {
            profile_projects: Some(&profile),
            profile_tabs: None,
            project_selections: Some(&HashMap::new()),
            projects: &["AA", "BB", "CC", "DD"].map(project),
            available_terminal_sessions: open,
            open,
            gateway: &GatewayMachine::default(),
            away: &tower_asleep(),
        })
    }

    /// Tabs AA (open here and on tower), BB (only on tower), CC, and logs; DD and scratch run
    /// only on tower, after CC.
    fn mixed_rail() -> TerminalRail {
        rail_while_tower_sleeps(
            &["AA", "BB", "CC"],
            &[
                local("aa"),
                on_tower("aa-1"),
                on_tower("bb"),
                local("cc"),
                on_tower("dd"),
                on_tower("scratch"),
                local("logs"),
            ],
        )
    }

    fn landing(
        rail: &TerminalRail,
        target: &HostSession,
        trigger: HostAwayLandingTrigger,
        input_since: Option<Duration>,
        opened_on_purpose: bool,
    ) -> HostAwayLanding {
        host_away_landing(HostAwayLandingSituation {
            target,
            rail,
            away: &tower_asleep(),
            trigger,
            input_since,
            opened_on_purpose,
        })
    }

    const TRIGGERS: [HostAwayLandingTrigger; 5] = [
        HostAwayLandingTrigger::Launch,
        HostAwayLandingTrigger::Switched,
        HostAwayLandingTrigger::PageShown,
        HostAwayLandingTrigger::HostWentAway,
        HostAwayLandingTrigger::AwayRefusal,
    ];

    #[test]
    fn a_target_away_moves_to_its_project_else_the_nearest_open_tab_ties_going_right() {
        let rail = mixed_rail();
        for (target, expected) in [
            (on_tower("aa-1"), local("aa")),
            (on_tower("bb"), local("cc")),
            (on_tower("dd"), local("logs")),
            (on_tower("scratch"), local("logs")),
            (on_tower("unknown"), local("logs")),
        ] {
            for trigger in TRIGGERS {
                assert_eq!(
                    landing(&rail, &target, trigger, None, false),
                    HostAwayLanding::Move(expected.clone()),
                    "{target} {trigger:?}"
                );
            }
        }
        let only_left = rail_while_tower_sleeps(&["AA"], &[local("aa"), on_tower("scratch")]);
        assert_eq!(
            landing(
                &only_left,
                &on_tower("scratch"),
                HostAwayLandingTrigger::Launch,
                None,
                false
            ),
            HostAwayLanding::Move(local("aa"))
        );
    }

    #[test]
    fn a_target_away_with_no_open_tab_that_answers_lands_home() {
        for profile in [&[][..], &["AA"]] {
            let rail = rail_while_tower_sleeps(profile, &[on_tower("aa"), on_tower("scratch")]);
            assert_eq!(
                landing(
                    &rail,
                    &on_tower("scratch"),
                    HostAwayLandingTrigger::Launch,
                    None,
                    false
                ),
                HostAwayLanding::Home,
                "{profile:?}"
            );
        }
    }

    #[test]
    fn a_target_that_answers_or_was_opened_on_purpose_stays() {
        let rail = mixed_rail();
        for trigger in TRIGGERS {
            assert_eq!(
                landing(&rail, &local("cc"), trigger, None, false),
                HostAwayLanding::Stay
            );
            assert_eq!(
                landing(&rail, &on_tower("dd"), trigger, None, true),
                HostAwayLanding::Stay
            );
        }
    }

    #[test]
    fn recent_input_keeps_a_shown_target_only_when_its_host_goes_away_or_refuses_it() {
        let rail = mixed_rail();
        let target = on_tower("aa-1");
        let moves = HostAwayLanding::Move(local("aa"));
        let recent = Some(HOST_AWAY_INPUT_RECENT_DURATION_MAX);
        let stale = Some(HOST_AWAY_INPUT_RECENT_DURATION_MAX + Duration::from_secs(1));
        for (trigger, after_recent_input) in [
            (HostAwayLandingTrigger::Launch, &moves),
            (HostAwayLandingTrigger::Switched, &moves),
            (HostAwayLandingTrigger::PageShown, &moves),
            (HostAwayLandingTrigger::HostWentAway, &HostAwayLanding::Stay),
            (HostAwayLandingTrigger::AwayRefusal, &HostAwayLanding::Stay),
        ] {
            assert_eq!(
                &landing(&rail, &target, trigger, recent, false),
                after_recent_input,
                "{trigger:?}"
            );
            assert_eq!(
                landing(&rail, &target, trigger, stale, false),
                moves,
                "{trigger:?}"
            );
        }
    }

    fn watch(
        target: &str,
        away: bool,
        refused_away: bool,
        page_visible: bool,
    ) -> HostAwayLandingWatch {
        HostAwayLandingWatch {
            target: on_tower(target),
            away,
            refused_away,
            page_visible,
        }
    }

    #[test]
    fn the_first_shown_session_lands_as_a_launch_and_later_ones_as_switches() {
        assert_eq!(
            host_away_landing_trigger(None, &watch("aa", true, false, true)),
            Some(HostAwayLandingTrigger::Launch)
        );
        assert_eq!(
            host_away_landing_trigger(
                Some(&watch("aa", false, false, true)),
                &watch("bb", true, false, true)
            ),
            Some(HostAwayLandingTrigger::Switched)
        );
    }

    #[test]
    fn a_shown_session_lands_again_on_return_to_the_page_or_when_its_host_turns_away() {
        let shown = watch("aa", false, false, true);
        for (current, expected) in [
            (watch("aa", false, false, false), None),
            (
                watch("aa", true, false, true),
                Some(HostAwayLandingTrigger::HostWentAway),
            ),
            (
                watch("aa", false, true, true),
                Some(HostAwayLandingTrigger::AwayRefusal),
            ),
            (watch("aa", false, false, true), None),
        ] {
            assert_eq!(
                host_away_landing_trigger(Some(&shown), &current),
                expected,
                "{current:?}"
            );
        }
        assert_eq!(
            host_away_landing_trigger(
                Some(&watch("aa", true, true, false)),
                &watch("aa", true, true, true)
            ),
            Some(HostAwayLandingTrigger::PageShown)
        );
        for (previous, current) in [
            (
                watch("aa", true, false, true),
                watch("aa", true, true, true),
            ),
            (
                watch("aa", false, true, true),
                watch("aa", true, true, true),
            ),
        ] {
            assert_eq!(
                host_away_landing_trigger(Some(&previous), &current),
                None,
                "a host that stays away lands the session once: {previous:?}"
            );
        }
        assert_eq!(
            host_away_landing_trigger(None, &watch("aa", true, false, false)),
            None,
            "a hidden page decides nothing"
        );
    }
}
