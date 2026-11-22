//! An app in its sandboxed frame, shared by a workspace's app tab and the app's own screen.

use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use leptos_i18n::td_string;
use leptos_use_event_listener::use_event_listener;
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    ProjectId,
    apps::{APP_GRANT_IDLE_LIFETIME, APP_GRANT_LIFETIME_MAX, AppId, AppLink},
    connections::ConnectionCredential,
};
use mimux_ui_contracts::test_ids;
use mimux_wire::file_preview;
use wasm_bindgen::JsValue;

use super::{
    api::{
        list_apps::{ListedApp, ListedAppState, refresh_listed_apps, use_listed_apps},
        mount_app::{AppMountFailure, mount_app},
    },
    app_frame_status::{AppFrameNotice, AppFrameStatus},
    app_frames::{AppFrameKey, AppFrames},
};
use crate::{
    shared::{foreground::ForegroundContext, grpc::report_request_error},
    views::connections::gateway::Gateway,
};

/// The message kind apps post to their parent to say where their frame is.
const LOCATION_REPORT_KIND: &str = "location";
/// The message kind apps post to their parent once a request answers `410`, their grant gone.
const EXPIRY_REPORT_KIND: &str = "expired";
/// Remounts this much before a grant could lapse, since the frame's own requests are unseen.
const APP_GRANT_REMOUNT_MARGIN_MS: f64 = 5.0 * 60.0 * 1000.0;
/// An expiry report this soon after the one that last remounted the frame shows it expired, with
/// Retry, so a grant that keeps answering `410` doesn't remount in a loop.
const APP_EXPIRY_REMOUNT_INTERVAL_MS: f64 = 60.0 * 1000.0;

/// What the frame's own window reports to mimux.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AppFrameReport {
    /// Where the frame is now.
    Location(AppLink),
    /// A request answered `410`, so the frame needs a new grant.
    Expired,
}

/// The report a message carries, when it came from the frame's own window and holds a report
/// mimux accepts.
fn frame_report(
    from_frame: bool,
    kind: Option<&str>,
    link: Option<&str>,
) -> Option<AppFrameReport> {
    if !from_frame {
        return None;
    }
    match kind? {
        LOCATION_REPORT_KIND => AppLink::try_new(link?.to_owned())
            .ok()
            .map(AppFrameReport::Location),
        EXPIRY_REPORT_KIND => Some(AppFrameReport::Expired),
        _ => None,
    }
}

/// Whether an expiry report at `now_ms` remounts the frame, given when one last did.
fn expiry_remounts(remounted_at_ms: Option<f64>, now_ms: f64) -> bool {
    remounted_at_ms.is_none_or(|at_ms| now_ms - at_ms >= APP_EXPIRY_REMOUNT_INTERVAL_MS)
}

/// When a frame's grant was issued and when the user last saw the frame, in milliseconds since
/// the epoch.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AppGrantClock {
    issued_at_ms: f64,
    seen_at_ms: f64,
}

impl AppGrantClock {
    const fn new(now_ms: f64) -> Self {
        Self {
            issued_at_ms: now_ms,
            seen_at_ms: now_ms,
        }
    }

    /// The clock of a grant a mount answered with now, issued `grant_age` ago.
    fn mounted(now_ms: f64, grant_age: std::time::Duration) -> Self {
        Self {
            issued_at_ms: now_ms - grant_age.as_secs_f64() * 1000.0,
            seen_at_ms: now_ms,
        }
    }

    /// Whether the grant may have lapsed by now: unseen for nearly its idle lifetime, or issued
    /// nearly its whole lifetime ago.
    fn may_have_lapsed(self, now_ms: f64) -> bool {
        let lapses_after = |lifetime: std::time::Duration| {
            lifetime.as_secs_f64() * 1000.0 - APP_GRANT_REMOUNT_MARGIN_MS
        };
        now_ms - self.seen_at_ms >= lapses_after(APP_GRANT_IDLE_LIFETIME)
            || now_ms - self.issued_at_ms >= lapses_after(APP_GRANT_LIFETIME_MAX)
    }
}

#[derive(Clone)]
enum AppFrameState {
    Mounting { reopening: bool },
    Ready { grant: ConnectionCredential },
    Failed(AppFrameNotice),
}

fn failure_notice(locale: Locale, failure: AppMountFailure) -> AppFrameNotice {
    match failure {
        AppMountFailure::NotConfigured => AppFrameNotice::NotConfigured,
        AppMountFailure::ProjectUnavailable => AppFrameNotice::ProjectUnavailable,
        AppMountFailure::ProjectPathUnusable => AppFrameNotice::ProjectPathUnusable,
        AppMountFailure::Stopped => AppFrameNotice::Stopped,
        AppMountFailure::StartFailed => AppFrameNotice::StartFailed,
        AppMountFailure::Unreachable => AppFrameNotice::Unreachable,
        AppMountFailure::Request(error) => AppFrameNotice::RequestFailed {
            message: report_request_error("mounting an app failed", locale, &error, |locale, _| {
                td_string!(locale, apps.mount_unexpected).to_owned()
            }),
        },
    }
}

/// The frame's state, shared by the effects that mount, move and remount it.
#[derive(Clone, Copy)]
struct AppFrameSignals {
    state: RwSignal<AppFrameState>,
    /// The URL the iframe loads; each change loads a new iframe.
    source: RwSignal<Option<String>>,
    /// Where the frame is: where it opened, or the link it last reported.
    link: StoredValue<AppLink>,
    clock: StoredValue<AppGrantClock>,
    /// When an expiry report last remounted the frame, in milliseconds since the epoch.
    expiry_remounted_at_ms: StoredValue<Option<f64>>,
    /// Counts mounts, so a late answer to a replaced one is dropped.
    generation: StoredValue<u64>,
    key: StoredValue<AppFrameKey>,
    gateway: Gateway,
    frames: AppFrames,
}

impl AppFrameSignals {
    fn new(key: AppFrameKey, link: AppLink) -> Self {
        Self {
            state: RwSignal::new(AppFrameState::Mounting { reopening: false }),
            source: RwSignal::new(None),
            link: StoredValue::new(link),
            clock: StoredValue::new(AppGrantClock::new(js_sys::Date::now())),
            expiry_remounted_at_ms: StoredValue::new(None),
            generation: StoredValue::new(0),
            key: StoredValue::new(key),
            gateway: expect_context::<Gateway>(),
            frames: AppFrames::expect(),
        }
    }

    fn grant(self) -> Option<ConnectionCredential> {
        self.state.with(|state| match state {
            AppFrameState::Ready { grant } => Some(grant.clone()),
            AppFrameState::Mounting { .. } | AppFrameState::Failed(_) => None,
        })
    }

    /// Notes where the frame is, which a remount or a later visit opens.
    fn note_link(self, link: &AppLink) {
        self.link.set_value(link.clone());
        self.key
            .with_value(|key| self.frames.note_link(key, link.clone()));
    }

    /// Loads `link` in a new iframe under `grant`.
    fn load(self, grant: &ConnectionCredential, link: &AppLink) {
        self.note_link(link);
        let url = self
            .gateway
            .url(&mimux_wire::apps::mounted_url(grant, link));
        self.source.set(Some(url));
    }
}

/// Mounts the frame's app at a link, `true` saying the frame showed again past its grant.
fn mount_callback(
    frame: AppFrameSignals,
    app: AppId,
    project: Option<ProjectId>,
) -> Callback<(AppLink, bool)> {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    Callback::new(move |(link, reopening): (AppLink, bool)| {
        frame.generation.update_value(|generation| *generation += 1);
        let mounting = frame.generation.get_value();
        frame.state.set(AppFrameState::Mounting { reopening });
        frame.source.set(None);
        refresh_listed_apps(query_client, grpc_client.clone());
        let grpc_client = grpc_client.clone();
        let app = app.clone();
        let project = project.clone();
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let mounted = mount_app(&grpc_client, &app, &link, project.as_ref()).await;
            if frame.generation.try_get_value() != Some(mounting) {
                return;
            }
            // A start changes the app's state and may bring its mark.
            refresh_listed_apps(query_client, grpc_client);
            match mounted {
                Ok(grant) => {
                    frame
                        .clock
                        .set_value(AppGrantClock::mounted(js_sys::Date::now(), grant.age));
                    frame.load(&grant.credential, &link);
                    frame.state.set(AppFrameState::Ready {
                        grant: grant.credential,
                    });
                }
                Err(failure) => frame
                    .state
                    .set(AppFrameState::Failed(failure_notice(locale, failure))),
            }
        });
    })
}

/// Moves the frame to the link its place names, unless the frame is already there.
fn follow_link(frame: AppFrameSignals, link: Signal<Option<AppLink>>) {
    Effect::new(move |_| {
        let Some(desired) = link.get() else {
            return;
        };
        let Some(grant) = frame.grant() else {
            return;
        };
        if frame.link.with_value(|current| current != &desired) {
            frame.load(&grant, &desired);
        }
    });
}

/// Remounts at the frame's last link when it shows again after its grant may have lapsed.
fn remount_when_seen_late(
    frame: AppFrameSignals,
    shown: Signal<bool>,
    mount: Callback<(AppLink, bool)>,
) {
    let foreground = expect_context::<ForegroundContext>();
    Effect::new(move |was_seen: Option<bool>| {
        let seen = shown.get() && foreground.is_visible();
        let now = js_sys::Date::now();
        if was_seen == Some(true) && !seen {
            frame.clock.update_value(|clock| clock.seen_at_ms = now);
        }
        let ready = frame
            .state
            .with_untracked(|state| matches!(state, AppFrameState::Ready { .. }));
        if was_seen == Some(false) && seen && ready && frame.clock.get_value().may_have_lapsed(now)
        {
            mount.run((frame.link.get_value(), true));
        }
        seen
    });
}

/// Remounts at the frame's last link on the box the app moved to, or with the credential it
/// carries now, since the frame needs a grant that box issued to that credential's pairing.
fn remount_after_gateway_changes(frame: AppFrameSignals, mount: Callback<(AppLink, bool)>) {
    Effect::new(move |previous: Option<(u64, u64)>| {
        let generations = (
            frame.gateway.generation(),
            frame.gateway.credential_generation(),
        );
        if previous.is_some_and(|previous| previous != generations) {
            mount.run((frame.link.get_value(), true));
        }
        generations
    });
}

/// Remounts at the frame's last link when its page reports its grant expired, as after mimux
/// restarts, unless an expiry report remounted it a moment ago.
fn remount_on_expiry(frame: AppFrameSignals, mount: Callback<(AppLink, bool)>) {
    let ready = frame
        .state
        .with_untracked(|state| matches!(state, AppFrameState::Ready { .. }));
    if !ready {
        return;
    }
    let now = js_sys::Date::now();
    if expiry_remounts(frame.expiry_remounted_at_ms.get_value(), now) {
        frame.expiry_remounted_at_ms.set_value(Some(now));
        mount.run((frame.link.get_value(), true));
    } else {
        frame.source.set(None);
        frame
            .state
            .set(AppFrameState::Failed(AppFrameNotice::ExpiredAgain));
    }
}

/// Accepts the location and expiry reports the frame's own window posts.
fn listen_for_frame_reports(
    frame: AppFrameSignals,
    frame_ref: NodeRef<leptos::html::Iframe>,
    on_location: Callback<AppLink>,
    mount: Callback<(AppLink, bool)>,
) {
    let _ = use_event_listener(window(), leptos::ev::message, move |event| {
        let from_frame = frame_ref.get_untracked().is_some_and(|element| {
            event
                .source()
                .zip(element.content_window())
                .is_some_and(|(source, window)| js_sys::Object::is(&source, &window))
        });
        if !from_frame {
            return;
        }
        let data = event.data();
        let field = |name: &str| {
            js_sys::Reflect::get(&data, &JsValue::from_str(name))
                .ok()
                .and_then(|value| value.as_string())
        };
        match frame_report(
            from_frame,
            field("mimux").as_deref(),
            field("link").as_deref(),
        ) {
            Some(AppFrameReport::Location(reported)) => {
                frame.note_link(&reported);
                on_location.run(reported);
            }
            Some(AppFrameReport::Expired) => remount_on_expiry(frame, mount),
            None => {}
        }
    });
}

/// What the frame shows in place of the app's page, if anything.
fn frame_notice(
    frame: AppFrameSignals,
    listed: Memo<Option<ListedApp>>,
) -> Memo<Option<AppFrameNotice>> {
    Memo::new(move |_| {
        frame.state.with(|state| match state {
            AppFrameState::Mounting { reopening: true } => Some(AppFrameNotice::Reopening),
            AppFrameState::Mounting { reopening: false } => Some(listed.with(|listed| {
                listed
                    .as_ref()
                    .filter(|listed| listed.state != ListedAppState::Ready)
                    .and_then(ListedApp::start_command_label)
                    .map_or(AppFrameNotice::Opening, |command| {
                        AppFrameNotice::Starting { command }
                    })
            })),
            AppFrameState::Ready { .. } => None,
            AppFrameState::Failed(notice) => Some(notice.clone()),
        })
    })
}

/// Frames `app`, scoped to `project` when given, mounting it on creation and again when shown
/// past its grant's limits. The frame follows `link` while its place shows it, and reports the
/// links the app posts through `on_location`.
#[component]
pub(crate) fn AppFrame(
    app: AppId,
    #[prop(optional_no_strip)] project: Option<ProjectId>,
    key: AppFrameKey,
    /// Whether the user sees this frame now.
    #[prop(into)]
    shown: Signal<bool>,
    /// Where the frame's place says it is, while that place shows it.
    #[prop(into)]
    link: Signal<Option<AppLink>>,
    on_location: Callback<AppLink>,
) -> impl IntoView {
    let apps = use_listed_apps();
    let listed_app = app.clone();
    let listed = Memo::new(move |_| {
        apps.with(|apps| apps.iter().find(|listed| listed.id == listed_app).cloned())
    });
    let fallback_name = app.to_string();
    let app_name = Signal::derive(move || {
        listed.with(|listed| {
            listed
                .as_ref()
                .map_or_else(|| fallback_name.clone(), |listed| listed.name.to_string())
        })
    });
    let initial_link = link
        .get_untracked()
        .or_else(|| AppFrames::expect().link(&key))
        .unwrap_or_default();
    let frame = AppFrameSignals::new(key, initial_link.clone());
    let frame_ref = NodeRef::<leptos::html::Iframe>::new();
    let mount = mount_callback(frame, app, project);
    mount.run((initial_link, false));
    follow_link(frame, link);
    remount_when_seen_late(frame, shown, mount);
    remount_after_gateway_changes(frame, mount);
    listen_for_frame_reports(frame, frame_ref, on_location, mount);
    let notice = frame_notice(frame, listed);
    let retry = Callback::new(move |()| mount.run((frame.link.get_value(), false)));

    view! {
        <div class="app-frame" data-testid=test_ids::APP_FRAME.value()>
            {move || {
                notice
                    .get()
                    .map(|notice| {
                        view! { <AppFrameStatus app_name notice on_retry=retry /> }
                    })
            }}
            {move || {
                frame
                    .source
                    .get()
                    .map(|source| {
                        view! {
                            <iframe
                                node_ref=frame_ref
                                class="app-frame-page"
                                src=source
                                sandbox=file_preview::SANDBOX_TOKENS
                                allow=file_preview::FRAME_PERMISSIONS
                                referrerpolicy="no-referrer"
                                title=move || app_name.get()
                            ></iframe>
                        }
                    })
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_reports_count_only_from_the_frames_own_window_with_a_usable_link() {
        let report = |from_frame, kind, link| frame_report(from_frame, kind, link);
        assert_eq!(
            report(true, Some("location"), Some("rounds/dawn/2/")),
            Some(AppFrameReport::Location(
                AppLink::try_new("rounds/dawn/2/".to_owned()).unwrap()
            ))
        );
        assert_eq!(
            report(true, Some("location"), Some("")),
            Some(AppFrameReport::Location(AppLink::default())),
            "the empty link is the app's root"
        );
        assert_eq!(
            report(false, Some("location"), Some("rounds/dawn/2/")),
            None,
            "another window"
        );
        for link in [
            Some("../../api/files"),
            Some("/rounds/"),
            Some("https://example.com/"),
            None,
        ] {
            assert_eq!(report(true, Some("location"), link), None, "{link:?}");
        }
        assert_eq!(report(true, Some("title"), Some("rounds/")), None);
        assert_eq!(report(true, None, Some("rounds/")), None);
    }

    #[test]
    fn expiry_reports_count_only_from_the_frames_own_window() {
        assert_eq!(
            frame_report(true, Some("expired"), None),
            Some(AppFrameReport::Expired)
        );
        assert_eq!(frame_report(false, Some("expired"), None), None);
    }

    #[test]
    fn an_expiry_report_remounts_unless_one_did_a_moment_ago() {
        let minute = 60_000.0;
        assert!(expiry_remounts(None, 0.0), "the first report");
        assert!(
            !expiry_remounts(Some(10.0 * minute), 10.5 * minute),
            "half a minute after the last remount"
        );
        assert!(expiry_remounts(Some(10.0 * minute), 11.0 * minute));
    }

    #[test]
    fn a_frame_remounts_once_its_grant_may_have_lapsed() {
        let minute = 60_000.0;
        let clock = AppGrantClock::new(0.0);
        assert!(!clock.may_have_lapsed(90.0 * minute));
        assert!(
            clock.may_have_lapsed(116.0 * minute),
            "unseen nearly two hours"
        );

        let mut seen = clock;
        let hour = 60.0 * minute;
        seen.seen_at_ms = 23.0 * hour;
        assert!(!seen.may_have_lapsed(23.5 * hour));
        assert!(
            seen.may_have_lapsed(23.95 * hour),
            "issued nearly a day ago however recently seen"
        );

        let mut reused = AppGrantClock::mounted(23.0 * hour, std::time::Duration::from_hours(20));
        assert!(!reused.may_have_lapsed(24.0 * hour));
        reused.seen_at_ms = 26.5 * hour;
        assert!(
            reused.may_have_lapsed(26.95 * hour),
            "a reused grant lapses a day after its first mount"
        );
    }
}
