//! The away panel: what the terminal area shows for a session whose host is asleep or off,
//! with ways to check it again, move to a box that answers, or close the tab.

use std::time::Duration;

use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{host_away_since, host_away_title, use_i18n};
use mimux_models::{
    GatewayMachine, HostSession, Project, RemoteHostTime, RemoteHostUnavailable, SessionName,
};
use mimux_ui_contracts::test_ids;
use num_traits::ToPrimitive as _;

use super::super::{
    api::create_project_terminal_sessions::{self, create_project_terminal_sessions},
    available_terminal_sessions::AvailableTerminalSessionsContext,
    terminal_model::{
        away_hosts::AwayHosts,
        project_sessions::{project_for_session, project_session_names},
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        device_time::device_time,
        error::log_error,
        toast::toast_context::ToastContext,
        ui::button::{Button, ButtonSize, ButtonVariant},
    },
    views::{
        connections::host_wake_action::HostWakeAction,
        projects::{active_projects, api::query::use_list_projects},
    },
};

/// How often the panel rereads the clock, so its "how long ago" stays within a minute.
const HOST_AWAY_CLOCK_TICK_DURATION: Duration = Duration::from_secs(30);
/// How long a check may wait for the terminal to start trying its host before it reads as failed.
const HOST_AWAY_CHECK_START_DURATION_MAX: Duration = Duration::from_secs(5);

/// Where the panel offers to go instead: the project's session on a box that answers, or the
/// project's next session started on the box the app calls.
#[derive(Clone, Debug, Eq, PartialEq)]
enum HostAwayAlternative {
    Open(HostSession),
    Start(HostSession),
}

impl HostAwayAlternative {
    const fn session(&self) -> &HostSession {
        match self {
            Self::Open(session) | Self::Start(session) => session,
        }
    }
}

/// The project's first session in rail order on a host that answers and runs it, else its
/// canonical session on `gateway`, which no answering box runs then.
fn host_away_alternative(
    project: &Project,
    projects: &[Project],
    running: &[HostSession],
    away: &AwayHosts,
    gateway: &GatewayMachine,
) -> HostAwayAlternative {
    project_session_names(project, projects, running, &[], gateway)
        .into_iter()
        .find(|session| running.contains(session) && !away.runs(session))
        .map_or_else(
            || {
                HostAwayAlternative::Start(
                    gateway.session(SessionName::from(project.mux_session_name().clone())),
                )
            },
            HostAwayAlternative::Open,
        )
}

/// How a check of the host that the user asked for goes, as the terminal tries the host again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HostAwayCheck {
    Idle,
    /// Asked, before the terminal starts trying.
    Asked,
    Trying,
    StillAway,
    /// The terminal never started trying.
    Failed,
}

impl HostAwayCheck {
    /// The check once the terminal is or is not `trying` its host, as it does for the user's check
    /// or on its own once the host answers.
    const fn follow(self, trying: bool) -> Self {
        match (self, trying) {
            (Self::Idle, _) => Self::Idle,
            (_, true) => Self::Trying,
            (Self::Trying, false) => Self::StillAway,
            (settled, false) => settled,
        }
    }

    /// The check once the terminal has had [`HOST_AWAY_CHECK_START_DURATION_MAX`] to start trying.
    const fn waited(self) -> Self {
        match self {
            Self::Asked => Self::Failed,
            other => other,
        }
    }
}

/// The current time as the host listing dates it.
fn host_time_now() -> RemoteHostTime {
    RemoteHostTime::from_unix_millis(js_sys::Date::now().to_i64().unwrap_or_default())
}

fn host_away_elapsed(since: RemoteHostTime, now: RemoteHostTime) -> Duration {
    Duration::from_millis(
        u64::try_from(now.unix_millis().saturating_sub(since.unix_millis())).unwrap_or_default(),
    )
}

/// The current time, advancing while the calling view lives.
fn use_host_time_clock() -> ReadSignal<RemoteHostTime> {
    let now = RwSignal::new(host_time_now());
    let timer = set_interval_with_handle(
        move || now.set(host_time_now()),
        HOST_AWAY_CLOCK_TICK_DURATION,
    )
    .ok();
    on_cleanup(move || {
        if let Some(timer) = timer {
            timer.clear();
        }
    });
    now.read_only()
}

/// Covers the terminal area for `session`, whose host refused its terminal as away.
#[component]
pub(in crate::views::terminal) fn TerminalHostAway(
    #[prop(into)] session: Signal<Option<HostSession>>,
    /// Why the host refused the terminal and since when, as the refusal said.
    #[prop(into)]
    refusal: Signal<Option<RemoteHostUnavailable>>,
    /// Whether the terminal is trying its host again.
    #[prop(into)]
    trying: Signal<bool>,
    /// Asks the server to try the host now.
    check: Callback<()>,
    close: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let unavailable = Memo::new(move |_| {
        let listed = session.with(|session| {
            let session = session.as_ref()?;
            available
                .away_hosts()
                .running(session)
                .map(|away| away.unavailable().clone())
        });
        listed.or_else(|| refusal.get())
    });
    let host = Memo::new(move |_| {
        unavailable.with(|unavailable| {
            unavailable
                .as_ref()
                .map(|unavailable| unavailable.host().to_string())
        })
    });
    let now = use_host_time_clock();
    let title = move || {
        unavailable
            .get()
            .map(|unavailable| host_away_title(i18n.get_locale(), &unavailable))
    };
    let since = move || {
        let since = unavailable.with(|unavailable| unavailable.as_ref()?.since())?;
        let locale = i18n.get_locale();
        Some(host_away_since(
            locale,
            &device_time(locale)(since),
            host_away_elapsed(since, now.get()),
        ))
    };
    let initial = move || {
        host.with(|host| {
            host.as_deref()
                .and_then(|host| host.chars().next())
                .map(|initial| initial.to_uppercase().collect::<String>())
        })
    };
    let session_name =
        move || session.with(|session| session.as_ref().map(|session| session.name().to_string()));
    let reconnects = move || {
        host.get().map(|host| {
            td_string!(
                i18n.get_locale(),
                host_away.reconnects,
                host = host.as_str()
            )
        })
    };

    view! {
        <section
            class="terminal-host-away"
            data-testid=test_ids::TERMINAL_HOST_AWAY.value()
            aria-labelledby="terminal-host-away-title"
        >
            <div class="terminal-host-away-mark" aria-hidden="true">
                {initial}
            </div>
            <p class="terminal-host-away-session">{session_name}</p>
            <h2 id="terminal-host-away-title" class="terminal-host-away-title">
                {title}
            </h2>
            <p class="terminal-host-away-since">{since}</p>
            <p class="terminal-host-away-reconnects">{reconnects}</p>
            <div class="terminal-host-away-actions">
                <HostWakeAction host=Signal::derive(move || {
                    unavailable
                        .with(|unavailable| {
                            unavailable.as_ref().map(|unavailable| unavailable.host().clone())
                        })
                }) />
                <HostAwayAlternativeAction session />
                <HostAwayQuietActions session host trying check close />
            </div>
        </section>
    }
}

/// The button that opens the project's session on a box that answers, or starts one on the box
/// the app calls; a session outside any project offers none.
#[component]
fn HostAwayAlternativeAction(session: Signal<Option<HostSession>>) -> impl IntoView {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    let projects = use_list_projects();
    let navigation = use_app_navigation();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let starting = RwSignal::new(false);
    // The starts a box refused for having no checkout of the project, which the panel stops
    // offering.
    let refused_starts = RwSignal::new(Vec::<HostSession>::new());
    let alternative = Memo::new(move |_| {
        let projects = active_projects(projects.get().and_then(Result::ok).unwrap_or_default());
        let session = session.get()?;
        let project = project_for_session(&projects, &session)?;
        let alternative = host_away_alternative(
            project,
            &projects,
            &available.session_names_or_empty(),
            &available.away_hosts(),
            &gateway.machine(),
        );
        if let HostAwayAlternative::Start(start) = &alternative
            && refused_starts.with(|refused| refused.contains(start))
        {
            return None;
        }
        Some((project.clone(), alternative))
    });
    let label = move || {
        let (project, alternative) = alternative.get()?;
        let host = alternative
            .session()
            .host()
            .map_or_else(|| gateway.name(), ToString::to_string);
        let project = project.display_name();
        let locale = i18n.get_locale();
        Some(match alternative {
            HostAwayAlternative::Open(_) => td_string!(
                locale,
                host_away.open_on,
                project = project.as_ref(),
                host = host.as_str()
            ),
            HostAwayAlternative::Start(_) => td_string!(
                locale,
                host_away.start_on,
                project = project.as_ref(),
                host = host.as_str()
            ),
        })
    };
    let act = Callback::new(move |()| {
        let Some((project, alternative)) = alternative.get_untracked() else {
            return;
        };
        let session = match alternative {
            HostAwayAlternative::Open(session) => {
                navigation.terminal.terminal(session);
                return;
            }
            HostAwayAlternative::Start(session) => session,
        };
        if starting.get_untracked() {
            return;
        }
        starting.set(true);
        let client = client.clone();
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let result = create_project_terminal_sessions(
                &client,
                project.id(),
                session.host(),
                std::slice::from_ref(session.name()),
            )
            .await;
            starting.try_set(false);
            match result {
                Ok(()) => navigation.terminal.created(session),
                Err(error) => {
                    available.refetch();
                    toasts.error(create_project_terminal_sessions::creation_failure_message(
                        locale,
                        project.display_name(),
                        &error,
                    ));
                    if create_project_terminal_sessions::checkout_missing_host(&error).is_some() {
                        refused_starts.try_update(|refused| refused.push(session));
                    }
                    log_error("starting a project session off an away host failed", error);
                }
            }
        });
    });
    view! {
        <Show when=move || alternative.with(Option::is_some)>
            <Button
                variant=ButtonVariant::Secondary
                test_id=test_ids::TERMINAL_HOST_AWAY_ALTERNATIVE.value()
                loading=Signal::derive(move || starting.get())
                on_click=act
            >
                {label}
            </Button>
        </Show>
    }
}

/// Check again, which says how the check goes, and Close tab.
#[component]
fn HostAwayQuietActions(
    session: Signal<Option<HostSession>>,
    host: Memo<Option<String>>,
    trying: Signal<bool>,
    check: Callback<()>,
    close: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let state = RwSignal::new(HostAwayCheck::Idle);
    let ask_generation = StoredValue::new(0_u64);
    Effect::new(move |_| {
        session.track();
        state.set(HostAwayCheck::Idle);
    });
    Effect::new(move |_| {
        let trying = trying.get();
        let next = state.get_untracked().follow(trying);
        if state.get_untracked() != next {
            state.set(next);
        }
    });
    let checking = Signal::derive(move || {
        trying.get() || matches!(state.get(), HostAwayCheck::Asked | HostAwayCheck::Trying)
    });
    let ask = Callback::new(move |()| {
        if checking.get_untracked() {
            return;
        }
        let generation = ask_generation.get_value().wrapping_add(1);
        ask_generation.set_value(generation);
        state.set(HostAwayCheck::Asked);
        check.run(());
        spawn_local(async move {
            let wait_ms = HOST_AWAY_CHECK_START_DURATION_MAX
                .as_millis()
                .to_u32()
                .unwrap_or(u32::MAX);
            TimeoutFuture::new(wait_ms).await;
            if ask_generation.try_get_value() == Some(generation) {
                state.try_update(|state| *state = state.waited());
            }
        });
    });
    let outcome = move || {
        let host = host.get().unwrap_or_default();
        let locale = i18n.get_locale();
        match state.get() {
            HostAwayCheck::StillAway if !checking.get() => Some(td_string!(
                locale,
                host_away.check_still_away,
                host = host.as_str()
            )),
            HostAwayCheck::Failed if !checking.get() => Some(td_string!(
                locale,
                host_away.check_failed,
                host = host.as_str()
            )),
            _ => None,
        }
    };
    view! {
        <div class="terminal-host-away-quiet-actions">
            <Button
                variant=ButtonVariant::Ghost
                size=ButtonSize::Compact
                test_id=test_ids::TERMINAL_HOST_AWAY_CHECK.value()
                disabled=checking
                on_click=ask
            >
                {move || {
                    if checking.get() {
                        t_string!(i18n, host_away.checking)
                    } else {
                        t_string!(i18n, host_away.check_again)
                    }
                }}
            </Button>
            <Button
                variant=ButtonVariant::Ghost
                size=ButtonSize::Compact
                test_id=test_ids::TERMINAL_HOST_AWAY_CLOSE.value()
                on_click=close
            >
                {move || t_string!(i18n, project_sessions.close_tab)}
            </Button>
        </div>
        <p class="terminal-host-away-check" role="status">
            {outcome}
        </p>
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        MachineName, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
        ProjectStatus, RemoteHost, RemoteHostConnection, RemoteHostListing, RemoteHostSessions,
        RemoteHostUnavailableCause,
    };

    use super::*;

    fn project(id: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(id.to_owned()).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Active,
        )
    }

    fn on(host: &str, name: &str) -> HostSession {
        HostSession::remote(
            RemoteHost::try_new(host.to_owned()).unwrap(),
            SessionName::try_new(name.to_owned()).unwrap(),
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

    fn alternative(running: &[HostSession]) -> HostAwayAlternative {
        let projects = [project("cove"), project("mux")];
        host_away_alternative(
            &projects[0],
            &projects,
            running,
            &tower_asleep(),
            &GatewayMachine::new(Some(MachineName::try_new("gus".to_owned()).unwrap())),
        )
    }

    #[test]
    fn the_panel_opens_the_projects_session_on_a_box_that_answers_the_box_the_app_calls_first() {
        assert_eq!(
            alternative(&[
                on("tower", "cove"),
                on("lab", "cove-2"),
                on("gus", "cove-3")
            ]),
            HostAwayAlternative::Open(on("gus", "cove-3"))
        );
        assert_eq!(
            alternative(&[on("tower", "cove"), on("lab", "cove-2"), on("gus", "mux")]),
            HostAwayAlternative::Open(on("lab", "cove-2"))
        );
    }

    #[test]
    fn with_no_session_of_the_project_on_a_box_that_answers_the_panel_starts_one_where_the_app_calls()
     {
        assert_eq!(
            alternative(&[on("tower", "cove"), on("gus", "mux")]),
            HostAwayAlternative::Start(on("gus", "cove"))
        );
    }

    #[test]
    fn a_check_reads_still_away_once_the_terminal_tried_and_failed_if_it_never_tried() {
        let tried = HostAwayCheck::Asked
            .follow(false)
            .follow(true)
            .follow(false);
        assert_eq!(tried, HostAwayCheck::StillAway);
        assert_eq!(tried.waited(), HostAwayCheck::StillAway);
        assert_eq!(HostAwayCheck::Asked.waited(), HostAwayCheck::Failed);
        assert_eq!(
            HostAwayCheck::Asked.follow(true).waited(),
            HostAwayCheck::Trying,
            "a check under way does not time out"
        );
        assert_eq!(
            HostAwayCheck::Idle.follow(true).follow(false),
            HostAwayCheck::Idle,
            "the terminal trying on its own reports nothing"
        );
        assert_eq!(
            HostAwayCheck::StillAway.follow(true).follow(false),
            HostAwayCheck::StillAway
        );
    }
}
