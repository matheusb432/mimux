//! The Summary tab (the "Sessions" screen): a picker over tracked agent
//! sessions and the per-session views it routes to. `Picker` lists sessions;
//! selecting one opens `SessionView`, which dispatches on the session's `Mode`
//! to either `RichSessionView` (owns the per-session transport by driving a raw
//! `WebSocket` through the shared `ConnCore` `Conn` driver, streaming the feed
//! into a `Store` and providing it to SessionAppBar/Feed via context) or
//! `TrackedOnlySessionView` (a static empty state, no socket). Pure card helpers
//! (`session_heading`/`relative_time`/…) live at the bottom and unit-test on the
//! host.

pub mod api;

use js_sys::Date;
use leptos::prelude::*;
use leptos_use::{UseIdleReturn, use_idle};
use send_wrapper::SendWrapper;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use transport::{
    client::ConnState,
    protocol::{ServerText, TermServerMsg, decode_server_text},
};
use web_sys::MessageEvent;
use wire::{AgentStatus, ClientMsg, HunkOp, Mode, SessionInfo, StepState};

use crate::{
    app::{Nav, Route, SettingsReturn, open_settings},
    conn::{Conn, ConnConfig, ConnHandle},
    shared::ui::{AppBar, EmptyState, Eyebrow, HeaderIconButton, NavRow, Pill, ScreenBody, Tone},
    store::{FeedItem, FeedKind, Store, ingest},
    transport::{ConnTone, conn_pill, ws_url},
};

/// What a session card's heading shows, in preference order: the Claude
/// session's title, its shortened session id, or the zellij session name
/// (untracked sessions). The variant drives styling — ids render mono — and
/// whether the zellij name is repeated above the heading as a group label.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SessionHeading {
    Title(String),
    ShortId(String),
    Name(String),
}

/// How many characters of a session id the heading shows — enough to tell
/// sessions apart at a glance without a full UUID on a phone-width card.
const HEADING_ID_CHARS: usize = 8;

fn session_heading(title: Option<&str>, session_id: Option<&str>, name: &str) -> SessionHeading {
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        return SessionHeading::Title(t.to_string());
    }
    if let Some(id) = session_id.filter(|i| !i.is_empty()) {
        return SessionHeading::ShortId(id.chars().take(HEADING_ID_CHARS).collect());
    }
    SessionHeading::Name(name.to_string())
}

/// How long ago an RFC3339 timestamp was, phrased for a phone card ("2m
/// ago") instead of the raw timestamp. Falls back to the raw string if it
/// doesn't parse — a visible-but-odd timestamp beats a blank field.
fn relative_time(timestamp: &str, now: OffsetDateTime) -> String {
    let Ok(then) = OffsetDateTime::parse(timestamp, &Rfc3339) else {
        return timestamp.to_string();
    };
    let secs = (now - then).whole_seconds().max(0);
    match secs {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// The optional secondary meta line under a session row: cwd, turn count,
/// last-seen (relative to `now`), joined by " · ", omitting any field that's
/// absent. `None` when there's nothing to show (untracked/plain terminal
/// sessions).
fn session_detail_line(
    cwd: Option<&str>,
    turn_count: Option<u32>,
    last_seen: Option<&str>,
    now: OffsetDateTime,
) -> Option<String> {
    let parts: Vec<String> = [
        cwd.map(str::to_string),
        turn_count.map(|n| format!("{n} turns")),
        last_seen.map(|t| format!("seen {}", relative_time(t, now))),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Wall-clock "now" via the browser's `Date` — `OffsetDateTime::now_utc`
/// needs a std clock this wasm32-unknown-unknown target doesn't provide.
#[expect(
    clippy::cast_possible_truncation,
    reason = "Date::now returns current unix milliseconds, well inside i64 for this app"
)]
fn browser_now() -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + Duration::milliseconds(Date::now() as i64)
}

/// The dot+chevron row skeleton shared by both `SessionHeading` variants:
/// a leading status dot, the heading-specific inner content, and a trailing
/// chevron. Only the inner content and the `titled` class vary.
fn session_heading_row(heading: SessionHeading, group: String) -> impl IntoView {
    let titled = !matches!(heading, SessionHeading::Name(_));
    let inner = match heading {
        SessionHeading::Name(text) => {
            view! { <h3 class="text-[13.5px] font-semibold tracking-[-0.01em]">{text}</h3> }
                .into_any()
        }
        SessionHeading::ShortId(id) => view! {
            <div class="min-w-0 flex-1">
                <div class="text-[9.5px] font-semibold tracking-[0.12em] uppercase text-faint mb-0.5 [font-family:ui-monospace,'JetBrains_Mono',monospace]">
                    {group}
                </div>
                <h3 class="text-[13.5px] font-semibold [overflow-wrap:anywhere] [font-family:ui-monospace,'JetBrains_Mono',monospace] tracking-[0.02em]">
                    {id}
                </h3>
            </div>
        }
        .into_any(),
        SessionHeading::Title(title) => view! {
            <div class="min-w-0 flex-1">
                <div class="text-[9.5px] font-semibold tracking-[0.12em] uppercase text-faint mb-0.5 [font-family:ui-monospace,'JetBrains_Mono',monospace]">
                    {group}
                </div>
                <h3 class="text-[13.5px] font-semibold tracking-[-0.01em] [overflow-wrap:anywhere]">
                    {title}
                </h3>
            </div>
        }
        .into_any(),
    };
    view! { <NavRow titled=titled>{inner}</NavRow> }
}

/// A single row in the Picker's session list.
#[component]
fn SessionCard(s: SessionInfo, on_click: Callback<()>) -> impl IntoView {
    let agent = s.agent.clone().unwrap_or_else(|| "shell".into());
    let rich = s.mode == Mode::Rich;
    let ended = s.status == Some(AgentStatus::Ended);
    let status_label = match s.status {
        Some(AgentStatus::Running) => Some("running"),
        Some(AgentStatus::Ended) => Some("ended"),
        None => None,
    };
    let detail = session_detail_line(
        s.cwd.as_deref(),
        s.turn_count,
        s.last_seen.as_deref(),
        browser_now(),
    );
    let heading = session_heading(s.title.as_deref(), s.session_id.as_deref(), &s.name);
    let group = s.name.clone();
    let agent_tone = if rich { Tone::Accent } else { Tone::Muted };

    view! {
        <button
            class=move || {
                if ended {
                    "sess-row block w-full text-left cursor-pointer text-inherit [font:inherit] border border-line rounded-[10px] bg-surface py-2.5 px-3 mb-2 opacity-[0.55]"
                } else {
                    "sess-row block w-full text-left cursor-pointer text-inherit [font:inherit] border border-line rounded-[10px] bg-surface py-2.5 px-3 mb-2"
                }
            }
            on:click=move |_| on_click.run(())
        >
            {session_heading_row(heading, group)}
            <div class="mt-[7px] ml-4 flex gap-1.5 items-center flex-wrap">
                <Pill label=agent.clone() tone=agent_tone />
                <Pill label=if rich { "rich" } else { "terminal" } tone=Tone::Muted />
                {status_label
                    .map(|label| {
                        let status_tone = if label == "running" {
                            Tone::Accent
                        } else {
                            Tone::Muted
                        };
                        view! { <Pill label=label tone=status_tone /> }
                    })}
            </div>
            {detail.map(|d| view! { <div class="mt-1 ml-4 text-[10.5px] text-faint">{d}</div> })}
        </button>
    }
}

#[component]
pub(crate) fn Picker() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let settings_return = use_context::<SettingsReturn>()
        .expect("SettingsReturn ctx")
        .0;
    let sessions =
        LocalResource::new(|| async move { api::fetch_sessions().await.unwrap_or_default() });

    view! {
        <div class="screen">
            <AppBar title="Summary">
                <div class="ml-auto flex items-center gap-1">
                    <HeaderIconButton
                        aria_label="Settings"
                        on_click=Callback::new(move |()| {
                            open_settings(nav, settings_return, Route::Picker);
                        })
                    >
                        <span class="text-[18px] leading-none">"\u{2699}"</span>
                    </HeaderIconButton>
                </div>
            </AppBar>
            <ScreenBody>
                <Eyebrow>"live · sessions"</Eyebrow>
                {move || match sessions.get() {
                    None => view! { <EmptyState>"loading…"</EmptyState> }.into_any(),
                    Some(list) if list.is_empty() => {
                        view! { <EmptyState>"no sessions yet"</EmptyState> }.into_any()
                    }
                    Some(list) => {
                        view! {
                            <For each=move || list.clone() key=|s| s.name.clone() let:s>
                                {
                                    let name = s.name.clone();
                                    let mode = s.mode.clone();
                                    view! {
                                        <SessionCard
                                            s=s
                                            on_click=Callback::new(move |()| {
                                                nav.set(Route::Session {
                                                    name: name.clone(),
                                                    mode: mode.clone(),
                                                });
                                            })
                                        />
                                    }
                                }
                            </For>
                        }
                            .into_any()
                    }
                }}
            </ScreenBody>
        </div>
    }
}

/// Provided to SessionAppBar/Feed by `SessionView`.
#[derive(Clone)]
struct Session {
    store: RwSignal<Store>,
    ready: RwSignal<ConnState>,
    locked: RwSignal<bool>,
}

#[component]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Leptos component props are owned values supplied by view!"
)]
pub(crate) fn SessionView(name: String, mode: Mode) -> impl IntoView {
    match mode {
        Mode::Rich => view! { <RichSessionView name=name /> }.into_any(),
        Mode::Terminal => view! { <TrackedOnlySessionView name=name /> }.into_any(),
    }
}

#[component]
fn RichSessionView(name: String) -> impl IntoView {
    let store = RwSignal::new(Store::default());
    let locked = RwSignal::new(false);
    let conn_state = RwSignal::new(ConnState::New);

    // Build the wss/ws URL from the live location.
    let loc = window().location();
    let protocol = loc.protocol().unwrap_or_else(|_| "http:".into());
    let host = loc.host().unwrap_or_default();
    let url = ws_url(&protocol, &host, &name);

    // Decode each inbound Text frame: rich `Envelope`s merge into the store by
    // seq (and advance the resume cursor), a `reset` control frame wipes the
    // feed (the ring can no longer bridge the gap), and a server `heartbeat`
    // gets a `HeartbeatAck` so an idle rich session stays alive past 45s.
    let on_frame = Box::new(move |handle: &ConnHandle, e: &MessageEvent| {
        let Some(text) = e.data().as_string() else {
            return;
        };
        match decode_server_text(&text) {
            Some(ServerText::Envelope(env)) => {
                let seq = env.seq;
                store.update(|s| ingest(s, &env));
                handle.observe_seq(seq);
            }
            Some(ServerText::Control(TermServerMsg::Reset)) => {
                store.update(Store::on_reset);
            }
            Some(ServerText::Control(TermServerMsg::Heartbeat)) => {
                handle.send_msg(&ClientMsg::HeartbeatAck);
            }
            // Mode/Cwd control frames and binary have no meaning on the rich
            // summary socket.
            Some(ServerText::Control(_)) | None => {}
        }
    }) as Box<dyn Fn(&ConnHandle, &MessageEvent)>;

    let conn = Conn::start(ConnConfig {
        url: Box::new(move || url.clone()),
        on_frame,
        // The core emits `SendResume { after: last_seq }` on open by itself.
        on_open: Box::new(|_| {}),
        on_state: Box::new(move |s| conn_state.set(s)),
        resume_enabled: true,
    });

    // Tear the driver down on unmount: shutdown removes the visibility/pageshow
    // listeners while their closures are alive, clears the timer, and closes the
    // socket — otherwise the raw DOM listeners would dangle.
    on_cleanup({
        let sw = SendWrapper::new(conn.clone());
        move || sw.shutdown()
    });

    // Stash the driver for the idle wiring (Task 6) via context.
    provide_context(IdleControls {
        conn: SendWrapper::new(conn.clone()),
    });
    provide_context(Session {
        store,
        ready: conn_state,
        locked,
    });

    // Idle re-auth. Override window via ?idleMs= for tests (mirrors Phase 2).
    let idle_ms = window()
        .location()
        .search()
        .ok()
        .and_then(|s| {
            web_sys::UrlSearchParams::new_with_str(&s)
                .ok()
                .and_then(|p| p.get("idleMs"))
        })
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(5 * 60 * 1000);

    let UseIdleReturn { idle, .. } = use_idle(idle_ms);

    // When idle flips true: suspend the driver (intentional close => no
    // auto-reconnect until Resume) and raise the lock overlay.
    let sw_conn_idle = SendWrapper::new(conn);
    Effect::new(move |_| {
        if idle.get() {
            sw_conn_idle.suspend();
            locked.set(true);
        }
    });

    view! {
        <div class="screen">
            <SessionAppBar name=name.clone() />
            {move || match store.get().session.map(|m| m.mode) {
                Some(Mode::Terminal) => {
                    view! {
                        <div class="flex-1 flex items-center justify-center text-center text-dim font-mono text-xs p-6">
                            "Terminal-mode session — the VT pane renders in R5."
                        </div>
                    }
                        .into_any()
                }
                _ => {
                    // Rich (or before the session event arrives): show the feed.
                    view! { <Feed /> }
                        .into_any()
                }
            }}
            <LockOverlay />
        </div>
    }
}

/// A session that's hook-tracked but whose hook-captured native transcript
/// isn't on disk (yet) — the resolver's `TrackedOnly` case (see
/// `sessions::resolve_session_mode` server-side). No socket is opened:
/// there's nothing to stream, so the empty state is static.
#[component]
fn TrackedOnlySessionView(name: String) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;

    view! {
        <div class="screen">
            <AppBar title=name.clone() on_back=Callback::new(move |()| nav.set(Route::Picker))>
                <OpenTerminalButton name=name.clone() />
            </AppBar>
            <ScreenBody>
                <EmptyState>
                    "no transcript for this session — open it in Terminal instead"
                </EmptyState>
            </ScreenBody>
        </div>
    }
}

/// The idle-lock handle: the live `Conn` driver, wrapped so it satisfies the
/// `Send + Sync` bound leptos context requires (safe — the wasm event loop is
/// single-threaded). `suspend`/`resume` gate reconnection around the lock.
#[derive(Clone)]
struct IdleControls {
    conn: SendWrapper<Conn>,
}

/// Jumps to the raw terminal for this session — the only input surface now
/// that the chat Composer is gone. Always attaches (`cwd: None`): the
/// session name doubles as the live zellij session name.
#[component]
fn OpenTerminalButton(name: String) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    view! {
        <button
            class="text-[10.5px] font-bold tracking-[0.04em] uppercase text-dim bg-transparent border border-line rounded-[7px] py-[5px] px-2.5 cursor-pointer hover:text-text hover:border-dim"
            on:click=move |_| {
                nav.set(Route::Term {
                    name: name.clone(),
                    cwd: None,
                });
            }
        >
            "Terminal"
        </button>
    }
}

/// The Rich session's own bar: unlike the shared `shared::ui::AppBar`, its
/// title tracks the store reactively (the session name arrives async over
/// the websocket), which that component's plain `String` title prop can't
/// carry — so this stays hand-inlined, marker classes plus their full
/// utility run (mirrors `shared::ui::app_bar::AppBar` verbatim) so it
/// survives a later `@utility shell-bar/shell-nav/shell-title` cleanup.
#[component]
fn SessionAppBar(name: String) -> impl IntoView {
    let sess = use_context::<Session>().expect("Session ctx");
    let nav = use_context::<Nav>().expect("Nav ctx").0;

    let title = move || {
        sess.store
            .get()
            .session
            .map_or_else(|| "…".into(), |m| m.name)
    };
    // One Memo so `ready`/`locked` are read once per change; both the class and
    // the label pull the cached (text, class) pair.
    let pill = Memo::new(move |_| conn_pill(sess.ready.get(), sess.locked.get()));

    view! {
        <div class="shell-bar flex items-center gap-[11px] pt-[calc(11px+env(safe-area-inset-top,0px))] px-3.5 pb-[9px] border-b border-line touch-pan-y select-none">
            <button
                class="shell-nav grid place-items-center bg-transparent border-0 cursor-pointer text-accent text-2xl font-light leading-none min-w-8 min-h-8"
                on:click=move |_| nav.set(Route::Picker)
            >
                "‹"
            </button>
            <span class="shell-title flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-base font-bold tracking-[-0.01em]">
                {title}
            </span>
            <OpenTerminalButton name=name.clone() />
            <span class=move || match pill.get().1 {
                ConnTone::Ok => {
                    "conn ml-auto flex items-center gap-1.5 text-[10px] font-bold tracking-[0.02em] rounded-md py-1 px-[9px] text-accent bg-[rgba(52,211,153,0.1)] border border-[rgba(52,211,153,0.25)]"
                }
                ConnTone::Wait => {
                    "conn ml-auto flex items-center gap-1.5 text-[10px] font-bold tracking-[0.02em] rounded-md py-1 px-[9px] text-amber bg-[rgba(251,191,36,0.1)] border border-[rgba(251,191,36,0.25)]"
                }
                ConnTone::Off => {
                    "conn ml-auto flex items-center gap-1.5 text-[10px] font-bold tracking-[0.02em] rounded-md py-1 px-[9px] text-faint bg-[rgba(100,116,139,0.14)] border border-[rgba(100,116,139,0.25)]"
                }
            }>
                <span class=move || match pill.get().1 {
                    ConnTone::Ok => {
                        "inline-block w-1.5 h-1.5 rounded-full bg-accent shadow-[0_0_6px_var(--accent)] animate-[pulse_2.4s_infinite]"
                    }
                    ConnTone::Wait => "inline-block w-1.5 h-1.5 rounded-full bg-amber",
                    ConnTone::Off => "inline-block w-1.5 h-1.5 rounded-full bg-faint",
                }></span>
                {move || pill.get().0}
            </span>
        </div>
    }
}

#[component]
fn Feed() -> impl IntoView {
    let sess = use_context::<Session>().expect("Session ctx");
    let items = move || sess.store.get().items;

    view! {
        <div class="flex-1 mx-[11px] mb-[9px] rounded-[10px] bg-bg2 border border-line p-3 font-mono text-[11.5px] leading-[1.6] text-text whitespace-pre-wrap overflow-auto">
            <For each=items key=|i: &FeedItem| i.key let:item>
                {match item.kind {
                    FeedKind::Prompt { text } => {
                        view! {
                            <div class="feed-line mb-[5px]">
                                <span class="prm text-accent">"› "</span>
                                {text}
                            </div>
                        }
                            .into_any()
                    }
                    FeedKind::Output { text } => {
                        view! { <div class="feed-line mb-[5px] text-text">{text}</div> }.into_any()
                    }
                    FeedKind::Step { text, state, detail, .. } => {
                        view! {
                            <div class="feed-line mb-[5px]">
                                <span class="step text-text">"• "</span>
                                {text}
                                {move || match state.get() {
                                    StepState::Running => {
                                        view! {
                                            <span class="text-dim">"… "</span>
                                            <span class="caret inline-block w-[7px] h-[13px] bg-accent align-[-2px] rounded-[1px] animate-[blink_1.1s_steps(1)_infinite]"></span>
                                        }
                                            .into_any()
                                    }
                                    StepState::Done => {
                                        match detail.get() {
                                            Some(d) => {
                                                view! {
                                                    <span class="text-dim">{format!(" — {d}")}</span>
                                                }
                                                    .into_any()
                                            }
                                            None => ().into_any(),
                                        }
                                    }
                                    StepState::Warn => {
                                        let d = detail.get().unwrap_or_default();
                                        let label = if d.is_empty() {
                                            "warning".to_string()
                                        } else {
                                            d
                                        };
                                        view! {
                                            <span class="text-amber">{format!(" — {label}")}</span>
                                        }
                                            .into_any()
                                    }
                                }}
                            </div>
                        }
                            .into_any()
                    }
                    FeedKind::Diff { hunks, .. } => {
                        // No bullet of its own: the adapter emits an "Edit <file>"
                        // step right before each diff (mockup B).
                        view! {
                            <div class="feed-line mb-[5px]">
                                {hunks
                                    .into_iter()
                                    .map(|h| {
                                        let (class, sign): (&str, &str) = match h.op {
                                            HunkOp::Add => ("hl hl-add block pl-3 text-accent", "+ "),
                                            HunkOp::Del => ("hl hl-del block pl-3 text-danger", "- "),
                                            HunkOp::Ctx => ("hl hl-ctx block pl-3 text-dim", "  "),
                                        };
                                        view! {
                                            <span class=class>{format!("{sign}{}", h.text)}</span>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        }
                            .into_any()
                    }
                    FeedKind::Warning { text } => {
                        view! {
                            <div class="feed-line mb-[5px]">
                                <span class="text-amber">{format!("⚠ {text}")}</span>
                            </div>
                        }
                            .into_any()
                    }
                    FeedKind::Error { text } => {
                        view! {
                            <div class="feed-line mb-[5px]">
                                <span class="text-danger">{text}</span>
                            </div>
                        }
                            .into_any()
                    }
                }}
            </For>
            {move || {
                sess.store
                    .get()
                    .status
                    .map(|st| {
                        view! {
                            <div class="feed-line mb-[5px]">
                                <span class="text-dim">{st.text.clone()}{" "}</span>
                                {st
                                    .busy
                                    .then(|| {
                                        view! {
                                            <span class="caret inline-block w-[7px] h-[13px] bg-accent align-[-2px] rounded-[1px] animate-[blink_1.1s_steps(1)_infinite]"></span>
                                        }
                                    })}
                            </div>
                        }
                    })
            }}
        </div>
    }
}

#[component]
fn LockOverlay() -> impl IntoView {
    let sess = use_context::<Session>().expect("Session ctx");
    let ctrl = use_context::<IdleControls>().expect("IdleControls");
    let locked = sess.locked;
    view! {
        <Show when=move || locked.get() fallback=|| ()>
            <div class="fixed inset-0 z-20 flex items-center justify-center bg-[rgba(5,9,18,0.72)] backdrop-blur-[2px] [-webkit-backdrop-filter:blur(2px)]">
                <div class="text-center text-text px-5">
                    <div class="mb-[14px] text-base">"Locked — tap Resume to reconnect"</div>
                    <button
                        class="text-sm font-bold text-[#04221a] bg-accent border-0 rounded-[10px] py-[11px] px-5 cursor-pointer"
                        on:click={
                            let ctrl = ctrl.clone();
                            move |_| {
                                ctrl.conn.resume();
                                locked.set(false);
                            }
                        }
                    >
                        "Resume"
                    </button>
                </div>
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn detail_line_joins_present_fields_with_middot() {
        let now = datetime!(2026 - 07 - 01 09:12:00 UTC);
        assert_eq!(
            session_detail_line(Some("/repo"), Some(3), Some("2026-07-01T09:10:00Z"), now),
            Some("/repo · 3 turns · seen 2m ago".to_string())
        );
    }

    #[test]
    fn detail_line_omits_absent_fields() {
        let now = datetime!(2026 - 07 - 01 09:12:00 UTC);
        assert_eq!(
            session_detail_line(None, Some(3), None, now),
            Some("3 turns".to_string())
        );
    }

    #[test]
    fn detail_line_is_none_when_everything_is_absent() {
        let now = datetime!(2026 - 07 - 01 09:12:00 UTC);
        assert_eq!(session_detail_line(None, None, None, now), None);
    }

    #[test]
    fn relative_time_is_just_now_under_a_minute() {
        let now = datetime!(2026 - 07 - 01 09:10:30 UTC);
        assert_eq!(relative_time("2026-07-01T09:10:00Z", now), "just now");
    }

    #[test]
    fn relative_time_rounds_down_to_whole_minutes() {
        let now = datetime!(2026 - 07 - 01 09:12:59 UTC);
        assert_eq!(relative_time("2026-07-01T09:10:00Z", now), "2m ago");
    }

    #[test]
    fn relative_time_switches_to_hours_past_an_hour() {
        let now = datetime!(2026 - 07 - 01 12:10:00 UTC);
        assert_eq!(relative_time("2026-07-01T09:10:00Z", now), "3h ago");
    }

    #[test]
    fn relative_time_switches_to_days_past_a_day() {
        let now = datetime!(2026 - 07 - 03 09:10:00 UTC);
        assert_eq!(relative_time("2026-07-01T09:10:00Z", now), "2d ago");
    }

    #[test]
    fn relative_time_falls_back_to_the_raw_string_when_unparsable() {
        let now = datetime!(2026 - 07 - 01 09:10:00 UTC);
        assert_eq!(relative_time("not-a-timestamp", now), "not-a-timestamp");
    }

    #[test]
    fn heading_prefers_the_claude_session_title() {
        assert_eq!(
            session_heading(Some("fix-the-tests"), Some("0ca6955d-6a29"), "cfg"),
            SessionHeading::Title("fix-the-tests".into())
        );
    }

    #[test]
    fn heading_falls_back_to_the_shortened_session_id() {
        assert_eq!(
            session_heading(None, Some("0ca6955d-6a29-4867-8f2c-8f43fa7ed868"), "cfg"),
            SessionHeading::ShortId("0ca6955d".into())
        );
    }

    #[test]
    fn heading_keeps_an_already_short_id_whole() {
        assert_eq!(
            session_heading(None, Some("ab12"), "cfg"),
            SessionHeading::ShortId("ab12".into())
        );
    }

    #[test]
    fn heading_falls_back_to_the_zellij_name_when_untracked() {
        assert_eq!(
            session_heading(None, None, "plain"),
            SessionHeading::Name("plain".into())
        );
    }

    #[test]
    fn heading_treats_empty_title_and_id_as_absent() {
        assert_eq!(
            session_heading(Some(""), Some(""), "cfg"),
            SessionHeading::Name("cfg".into())
        );
    }
}
