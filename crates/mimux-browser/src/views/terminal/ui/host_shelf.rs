//! The sheet an away host's shelf mark opens, and the dashed initial that stands for the host.

use std::time::Duration;

use gloo_timers::future::TimeoutFuture;
use leptos::{
    leptos_dom::helpers::{IntervalHandle, set_interval_with_handle},
    prelude::*,
    task::spawn_local,
};
use leptos_i18n::{t_string, td_string};
use mimux_client::{MimuxClient, request};
use mimux_i18n::{host_away_since, host_away_title, use_i18n};
use mimux_models::{GatewayMachine, HostSession, RemoteHost, RemoteHostTime};
use mimux_ui_contracts::{TestId, test_ids};
use mimux_wire::pb::RefreshRemoteHostsRequest;

use super::super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    close_session_tab::use_close_session_tab,
    host_away_landing::AwaySessionsOpenedOnPurpose,
    terminal_activity::TerminalActivityContext,
    terminal_model::{
        away_hosts::AwayHosts,
        terminal_tabs::{HostShelf, TerminalRail, TuckedTerminalTab},
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        device_time::device_time,
        error::log_error,
        grpc::RequestError,
        text_presentation::request_text_presentation,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            dialog::{DialogRoot, DialogSheet, DialogSheetPresentation},
            icon_button::IconButton,
            lucide_icon::LucideIcon,
        },
    },
    views::{
        connections::host_wake_action::HostWakeAction, projects::api::query::use_list_projects,
    },
};

/// How long Check again waits for the host to answer before saying it still does not, about as
/// long as the server's listing of a host takes to give up.
const HOST_SHELF_CHECK_DURATION_MAX: Duration = Duration::from_secs(10);
/// How often the open sheet updates how long ago the host went away, which it counts in minutes.
const HOST_SHELF_CLOCK_INTERVAL: Duration = Duration::from_secs(20);

/// The host's initial as its mark shows it.
fn host_initial(host: &RemoteHost) -> String {
    host.as_ref()
        .chars()
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect()
}

/// How large a [`HostMarkGlyph`] draws.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::views::terminal) enum HostMarkSize {
    /// Beside a session chip.
    Small,
    /// In the workspace rail.
    #[default]
    Standard,
}

impl HostMarkSize {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Standard => "standard",
        }
    }
}

/// How a [`HostMarkGlyph`] outlines the host's initial.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::views::terminal) enum HostMarkOutline {
    /// A host that answers.
    Solid,
    /// An away host, which does not answer.
    #[default]
    Dashed,
}

impl HostMarkOutline {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Dashed => "dashed",
        }
    }
}

/// The host's initial in an outline, dashed for an away host as the shape of a host that does not
/// answer.
#[component]
#[expect(clippy::needless_pass_by_value, reason = "Leptos props are owned")]
pub(in crate::views::terminal) fn HostMarkGlyph(
    host: RemoteHost,
    #[prop(optional)] size: HostMarkSize,
    #[prop(optional, into)] outline: Signal<HostMarkOutline>,
) -> impl IntoView {
    view! {
        <span
            class="host-mark-glyph"
            data-size=size.as_str()
            data-outline=move || outline.get().as_str()
            aria-hidden="true"
        >
            {host_initial(&host)}
        </span>
    }
}

/// The mark naming the host that runs `session`, when that is not the box the app calls.
fn session_host_mark(
    gateway: &GatewayMachine,
    away: &AwayHosts,
    session: &HostSession,
) -> Option<(RemoteHost, HostMarkOutline)> {
    let host = gateway.relative_host(session.host())?;
    let outline = if away.runs(session) {
        HostMarkOutline::Dashed
    } else {
        HostMarkOutline::Solid
    };
    Some((host, outline))
}

/// The small mark of the host that runs `session` on another box, which a tab or chip shows
/// before the session's own name; the accessible name says the host in words.
#[component]
pub(in crate::views::terminal) fn SessionHostMark(session: HostSession) -> impl IntoView {
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let mark = Memo::new(move |_| {
        session_host_mark(&gateway.machine(), &available.away_hosts(), &session)
    });
    move || {
        mark.get().map(|(host, outline)| {
            view! { <HostMarkGlyph host size=HostMarkSize::Small outline /> }
        })
    }
}

/// What Check again has found since the sheet opened.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum HostShelfCheck {
    #[default]
    Idle,
    Checking,
    StillAway,
    Failed,
}

/// Opens the sheet of an away host's tucked tabs, which [`HostShelfSheetView`] shows.
#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct HostShelfSheet {
    host: RwSignal<Option<RemoteHost>>,
    open: RwSignal<bool>,
    check: RwSignal<HostShelfCheck>,
    /// Counts checks, so a check that outlives its sheet leaves the next one's outcome alone.
    check_generation: StoredValue<u64>,
}

impl HostShelfSheet {
    pub(in crate::views::terminal) fn provide() -> Self {
        let sheet = Self {
            host: RwSignal::new(None),
            open: RwSignal::new(false),
            check: RwSignal::new(HostShelfCheck::Idle),
            check_generation: StoredValue::new(0),
        };
        provide_context(sheet);
        sheet
    }

    pub(in crate::views::terminal) fn open(self, host: RemoteHost) {
        self.check_generation
            .update_value(|generation| *generation += 1);
        self.check.set(HostShelfCheck::Idle);
        self.host.set(Some(host));
        self.open.set(true);
    }

    fn close(self) {
        self.open.set(false);
    }

    fn begin_check(self) -> u64 {
        self.check_generation
            .update_value(|generation| *generation += 1);
        self.check.set(HostShelfCheck::Checking);
        self.check_generation.get_value()
    }

    fn finish_check(self, generation: u64, outcome: HostShelfCheck) {
        if self.check_generation.try_get_value() == Some(generation)
            && self.check.try_get_untracked() == Some(HostShelfCheck::Checking)
        {
            self.check.try_set(outcome);
        }
    }
}

/// A host shelf's mark: the host's initial in a dashed outline with how many tabs it holds,
/// which opens the host's sheet.
#[component]
pub(in crate::views::terminal) fn HostShelfMark(
    host: RemoteHost,
    #[prop(into)] count: Signal<usize>,
    #[prop(into)] aria_label: Signal<String>,
    #[prop(optional, into)] active: Signal<bool>,
    #[prop(optional)] size: HostMarkSize,
    test_id: TestId,
    /// Runs before the sheet opens, as when the drawer the mark sits in closes.
    #[prop(optional)]
    on_open: Option<Callback<()>>,
) -> impl IntoView {
    let sheet = expect_context::<HostShelfSheet>();
    let opened = host.clone();
    let host_name = host.to_string();
    view! {
        <button
            type="button"
            class="ui-tab-rail-control host-shelf-mark"
            data-testid=test_id.value()
            data-host=host_name
            data-size=size.as_str()
            data-active=move || active.get().to_string()
            aria-label=move || aria_label.get()
            aria-haspopup="dialog"
            on:click=move |_| {
                if let Some(on_open) = on_open {
                    on_open.run(());
                }
                sheet.open(opened.clone());
            }
        >
            <HostMarkGlyph host size />
            <span class="host-shelf-mark-count" aria-hidden="true">
                {move || count.get()}
            </span>
        </button>
    }
}

/// The open sheet's host shelf, kept while the sheet closes after the shelf leaves the rail.
fn use_shown_shelf(sheet: HostShelfSheet, rail: Memo<TerminalRail>) -> Memo<Option<HostShelf>> {
    let current = Memo::new(move |_| {
        let host = sheet.host.get()?;
        rail.with(|rail| rail.shelf(&host).cloned())
    });
    Effect::new(move |_| {
        if sheet.open.get() && current.with(Option::is_none) {
            sheet.close();
        }
    });
    Memo::new(move |previous: Option<&Option<HostShelf>>| {
        current.get().or_else(|| previous.cloned().flatten())
    })
}

/// The device's clock in Unix milliseconds, refreshed while the sheet is open.
fn use_open_sheet_clock(sheet: HostShelfSheet) -> RwSignal<i64> {
    let now = RwSignal::new(device_now_millis());
    let interval = StoredValue::new(None::<IntervalHandle>);
    let stop = move || {
        if let Some(handle) = interval.try_get_value().flatten() {
            handle.clear();
        }
        interval.try_set_value(None);
    };
    Effect::new(move |_| {
        stop();
        if !sheet.open.get() {
            return;
        }
        now.set(device_now_millis());
        interval.set_value(
            set_interval_with_handle(
                move || {
                    now.try_set(device_now_millis());
                },
                HOST_SHELF_CLOCK_INTERVAL,
            )
            .ok(),
        );
    });
    on_cleanup(stop);
    now
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the clock's milliseconds fit an i64 for millions of years"
)]
fn device_now_millis() -> i64 {
    js_sys::Date::now() as i64
}

fn elapsed_since(since: RemoteHostTime, now_millis: i64) -> Duration {
    Duration::from_millis(
        u64::try_from(now_millis.saturating_sub(since.unix_millis())).unwrap_or_default(),
    )
}

/// The sheet of the away host whose mark opened it: its state, since when, its tucked tabs by
/// project to open or close, and Check again. It closes when the host answers.
#[component]
pub(in crate::views::terminal) fn HostShelfSheetView(rail: Memo<TerminalRail>) -> impl IntoView {
    let i18n = use_i18n();
    let sheet = expect_context::<HostShelfSheet>();
    let shelf = use_shown_shelf(sheet, rail);
    let now = use_open_sheet_clock(sheet);
    let title = Signal::derive(move || {
        shelf
            .with(|shelf| {
                shelf
                    .as_ref()
                    .map(|shelf| host_away_title(i18n.get_locale(), shelf.host.unavailable()))
            })
            .unwrap_or_default()
    });
    let since = move || {
        let since = shelf.with(|shelf| shelf.as_ref()?.host.unavailable().since())?;
        let locale = i18n.get_locale();
        Some(host_away_since(
            locale,
            &device_time(locale)(since),
            elapsed_since(since, now.get()),
        ))
    };
    let host_name = Signal::derive(move || {
        shelf
            .with(|shelf| shelf.as_ref().map(|shelf| shelf.host.host().to_string()))
            .unwrap_or_default()
    });
    let tabs = move || {
        shelf
            .with(|shelf| shelf.as_ref().map(|shelf| shelf.tabs.clone()))
            .unwrap_or_default()
    };

    view! {
        <DialogRoot open=sheet.open>
            <DialogSheet
                title
                description=""
                close_label=t_string!(i18n, common.close)
                presentation=DialogSheetPresentation::Floating
            >
                <div class="host-shelf" data-testid=test_ids::HOST_SHELF_SHEET.value()>
                    {move || since().map(|since| view! { <p class="host-shelf-since">{since}</p> })}
                    <section
                        class="host-shelf-tabs"
                        aria-label=move || {
                            td_string!(
                                i18n.get_locale(),
                                host_away.sheet_label,
                                host = host_name.get()
                            )
                                .to_owned()
                        }
                    >
                        <For
                            each=tabs
                            key=|tab| (tab.name.clone(), tab.session_names.clone())
                            let:tab
                        >
                            <HostShelfGroup tab sheet />
                        </For>
                    </section>
                    <HostWakeAction
                        host=Signal::derive(move || {
                            shelf
                                .with(|shelf| shelf.as_ref().map(|shelf| shelf.host.host().clone()))
                        })
                        variant=ButtonVariant::Secondary
                    />
                    <HostShelfCheckAgain sheet host_name />
                </div>
            </DialogSheet>
        </DialogRoot>
    }
}

/// The title of a sheet group of `sessions`: the project's name, except over its one session
/// when that session's own name already reads the same.
fn shelf_group_title(project_name: Option<String>, sessions: &[HostSession]) -> Option<String> {
    let project_name = project_name?;
    match sessions {
        [only] if only.name().to_string() == project_name => None,
        _ => Some(project_name),
    }
}

/// A rail tab's tucked sessions under its project's name.
#[component]
fn HostShelfGroup(tab: TuckedTerminalTab, sheet: HostShelfSheet) -> impl IntoView {
    let projects = use_list_projects();
    let project_id = tab.project_id.clone();
    let project_name = move || {
        let project_id = project_id.as_ref()?;
        projects.with(|projects| {
            projects
                .as_ref()?
                .as_ref()
                .ok()?
                .iter()
                .find(|project| project.id() == project_id)
                .map(|project| project.display_name().to_string())
        })
    };
    let session_names = tab.session_names.clone();
    let title = move || shelf_group_title(project_name(), &session_names);
    view! {
        <div class="host-shelf-group">
            {move || title().map(|name| view! { <h3 class="host-shelf-group-title">{name}</h3> })}
            <ul class="host-shelf-sessions">
                {tab
                    .session_names
                    .into_iter()
                    .map(|name| view! { <HostShelfSession name sheet /> })
                    .collect_view()}
            </ul>
        </div>
    }
}

/// One tucked session: opening it on purpose shows it, and its close button closes only its tab.
#[component]
fn HostShelfSession(name: HostSession, sheet: HostShelfSheet) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let opened_on_purpose = expect_context::<AwaySessionsOpenedOnPurpose>();
    let activity = expect_context::<TerminalActivityContext>();
    let close_session_tab = use_close_session_tab();
    let name = StoredValue::new(name);
    let program_title = move || {
        activity
            .title(&name.get_value())
            .map(|title| request_text_presentation(title.as_ref()))
    };
    let session_name = name.with_value(|name| name.name().to_string());
    let close_label = Signal::derive(move || {
        td_string!(
            i18n.get_locale(),
            host_away.close_named,
            name = name.with_value(|name| name.name().to_string())
        )
        .to_owned()
    });
    view! {
        <li class="host-shelf-session">
            <button
                type="button"
                class="host-shelf-session-open"
                data-testid=test_ids::HOST_SHELF_SESSION.value()
                data-tab-name=name.with_value(ToString::to_string)
                on:click=move |_| {
                    let name = name.get_value();
                    opened_on_purpose.record(name.clone());
                    sheet.close();
                    navigation.terminal.terminal(name);
                }
            >
                <span class="host-shelf-session-name">{session_name}</span>
                {move || {
                    program_title()
                        .map(|title| {
                            view! { <span class="host-shelf-session-title">{title}</span> }
                        })
                }}
            </button>
            <IconButton
                compact=true
                aria_label_signal=close_label
                test_id=test_ids::HOST_SHELF_CLOSE_TAB.value()
                on_click=Callback::new(move |()| {
                    let closing = close_session_tab.close(name.get_value());
                    spawn_local(async move {
                        closing.await;
                    });
                })
            >
                <LucideIcon icon=icondata::LuX size=18 />
            </IconButton>
        </li>
    }
}

/// Asks the server to try the host now, then says what it found: the sheet closes on its own
/// when the host answers.
#[component]
fn HostShelfCheckAgain(sheet: HostShelfSheet, host_name: Signal<String>) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let checking = Signal::derive(move || sheet.check.get() == HostShelfCheck::Checking);
    let status = move || {
        let locale = i18n.get_locale();
        let host = host_name.get();
        match sheet.check.get() {
            HostShelfCheck::Idle => None,
            HostShelfCheck::Checking => Some(td_string!(locale, host_away.checking).to_owned()),
            HostShelfCheck::StillAway => {
                Some(td_string!(locale, host_away.check_still_away, host = host).to_owned())
            }
            HostShelfCheck::Failed => {
                Some(td_string!(locale, host_away.check_failed, host = host).to_owned())
            }
        }
    };
    let check = Callback::new(move |()| {
        if sheet.check.get_untracked() == HostShelfCheck::Checking {
            return;
        }
        let generation = sheet.begin_check();
        let client = client.clone();
        spawn_local(async move {
            let result = client
                .terminal_sessions()
                .refresh_remote_hosts(request(RefreshRemoteHostsRequest {}))
                .await;
            if let Err(error) = result {
                log_error("checking an away host failed", RequestError::from(error));
                sheet.finish_check(generation, HostShelfCheck::Failed);
                return;
            }
            TimeoutFuture::new(
                u32::try_from(HOST_SHELF_CHECK_DURATION_MAX.as_millis()).unwrap_or(u32::MAX),
            )
            .await;
            sheet.finish_check(generation, HostShelfCheck::StillAway);
        });
    });
    view! {
        <div class="host-shelf-check">
            <p class="host-shelf-check-status" role="status">
                {status}
            </p>
            <Button
                variant=ButtonVariant::Secondary
                size=ButtonSize::Compact
                test_id=test_ids::HOST_SHELF_CHECK_AGAIN.value()
                disabled=checking
                on_click=check
            >
                {move || t_string!(i18n, host_away.check_again)}
            </Button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hosts_mark_shows_its_initial_in_upper_case() {
        let initial = |host: &str| host_initial(&RemoteHost::try_new(host.to_owned()).unwrap());
        assert_eq!(initial("tower"), "T");
        assert_eq!(initial("gus"), "G");
    }

    fn on(host: &str, name: &str) -> HostSession {
        HostSession::remote(
            RemoteHost::try_new(host.to_owned()).unwrap(),
            mimux_models::SessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    #[test]
    fn a_group_names_its_project_unless_its_one_session_reads_the_same() {
        let title = |project: Option<&str>, sessions: &[HostSession]| {
            shelf_group_title(project.map(str::to_owned), sessions)
        };
        assert_eq!(title(Some("work"), &[on("tower", "work")]), None);
        assert_eq!(
            title(Some("work"), &[on("tower", "work-2")]).as_deref(),
            Some("work")
        );
        assert_eq!(
            title(Some("work"), &[on("tower", "work"), on("tower", "work-2")]).as_deref(),
            Some("work")
        );
        assert_eq!(title(None, &[on("tower", "scratch")]), None);
    }

    #[test]
    fn another_hosts_session_shows_its_host_solid_while_it_answers_and_dashed_while_away() {
        let tower_asleep = AwayHosts::from_remote_hosts(&[mimux_models::RemoteHostSessions {
            host: RemoteHost::try_new("tower".to_owned()).unwrap(),
            listing: mimux_models::RemoteHostListing::Unreachable {
                reason: "timed out".to_owned(),
                cause: mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
                last_known_sessions: Vec::new(),
            },
            connection: mimux_models::RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }]);
        let gus = GatewayMachine::new(Some(
            mimux_models::MachineName::try_new("gus".to_owned()).unwrap(),
        ));
        let tower = RemoteHost::try_new("tower".to_owned()).unwrap();
        let lab = RemoteHost::try_new("lab".to_owned()).unwrap();
        assert_eq!(
            session_host_mark(&gus, &tower_asleep, &on("tower", "work")),
            Some((tower, HostMarkOutline::Dashed))
        );
        assert_eq!(
            session_host_mark(&gus, &tower_asleep, &on("lab", "work")),
            Some((lab, HostMarkOutline::Solid))
        );
        assert_eq!(
            session_host_mark(&gus, &tower_asleep, &on("gus", "work")),
            None,
            "the box the app calls needs no mark"
        );
        assert_eq!(
            session_host_mark(
                &gus,
                &tower_asleep,
                &HostSession::local(mimux_models::SessionName::try_new("work".to_owned()).unwrap())
            ),
            None
        );
    }

    #[test]
    fn elapsed_time_counts_from_the_outage_and_never_runs_backwards() {
        let since = RemoteHostTime::from_unix_millis(60_000);
        assert_eq!(elapsed_since(since, 180_000), Duration::from_mins(2));
        assert_eq!(elapsed_since(since, 0), Duration::ZERO);
    }
}
