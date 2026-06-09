//! Component tree: App routes Picker <-> SessionView. SessionView owns the
//! per-session transport (`use_websocket`) and provides the store + connection
//! state to AppBar/Feed via context. Per the spec's R2 line: picker, AppBar +
//! conn pill, mode routing, minimal prompt/output rendering.

use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_use::core::ConnectionReadyState;
use leptos_use::{use_idle, use_websocket_with_options, UseIdleReturn, UseWebSocketOptions, UseWebSocketReturn, ReconnectLimit};
use codee::string::JsonSerdeCodec;

use wire::{ClientMsg, Envelope, Mode, SessionInfo};

use crate::store::{ingest, FeedItem, FeedKind, Store};
use crate::theme::provide_theme;
use crate::transport::{conn_label, ws_url};

/// The selected session name (None => Picker, Some => SessionView).
#[derive(Clone)]
struct Selected(RwSignal<Option<String>>);

#[component]
pub fn App() -> impl IntoView {
    provide_theme();
    let selected = RwSignal::new(None::<String>);
    provide_context(Selected(selected));

    view! {
        <div id="app">
            {move || match selected.get() {
                None => view! { <Picker/> }.into_any(),
                Some(name) => view! { <SessionView name=name/> }.into_any(),
            }}
        </div>
    }
}

#[component]
fn Picker() -> impl IntoView {
    let selected = use_context::<Selected>().expect("Selected ctx").0;
    let sessions = RwSignal::new(None::<Vec<SessionInfo>>);

    // TODO(R3): move to a Resource tied to the owner so the fetch cancels on
    // unmount (back-nav re-mount currently re-fetches; harmless for R2).
    spawn_local(async move {
        let list = fetch_sessions().await.unwrap_or_default();
        sessions.set(Some(list));
    });

    view! {
        <div class="screen">
            <div class="appbar"><span class="title">"Sessions"</span></div>
            <div class="body">
                <div class="eyebrow">"live · sessions"</div>
                {move || match sessions.get() {
                    None => view! { <div class="empty">"loading…"</div> }.into_any(),
                    Some(list) if list.is_empty() =>
                        view! { <div class="empty">"no sessions yet"</div> }.into_any(),
                    Some(list) => view! {
                        <For
                            each=move || list.clone()
                            key=|s| s.name.clone()
                            let:s
                        >
                            {
                                let name = s.name.clone();
                                let agent = s.agent.clone().unwrap_or_else(|| "shell".into());
                                let rich = s.mode == Mode::Rich;
                                view! {
                                    <button
                                        class="sess"
                                        on:click=move |_| selected.set(Some(name.clone()))
                                    >
                                        <div class="top">
                                            <span class="dot"></span>
                                            <h3>{s.name.clone()}</h3>
                                            <span class="chev">"›"</span>
                                        </div>
                                        <div class="meta">
                                            <span class=move || if rich { "pill run" } else { "pill muted" }>
                                                {agent.clone()}
                                            </span>
                                            <span class="pill muted">
                                                {if rich { "rich" } else { "terminal" }}
                                            </span>
                                        </div>
                                    </button>
                                }
                            }
                        </For>
                    }.into_any(),
                }}
            </div>
        </div>
    }
}

async fn fetch_sessions() -> Result<Vec<SessionInfo>, ()> {
    let resp = gloo_net::http::Request::get("/sessions")
        .send()
        .await
        .map_err(|_| ())?;
    resp.json::<Vec<SessionInfo>>().await.map_err(|_| ())
}

/// Provided to AppBar/Feed by SessionView.
#[derive(Clone)]
struct Session {
    store: RwSignal<Store>,
    ready: Signal<ConnectionReadyState>,
    locked: RwSignal<bool>,
}

#[component]
fn SessionView(name: String) -> impl IntoView {
    let store = RwSignal::new(Store::default());
    let locked = RwSignal::new(false);

    // Build the wss/ws URL from the live location.
    let loc = window().location();
    let protocol = loc.protocol().unwrap_or_else(|_| "http:".into());
    let host = loc.host().unwrap_or_default();
    let url = ws_url(&protocol, &host, &name);

    // Push every decoded frame into the store via on_message (fires per frame —
    // robust vs. the latest-only `message` signal).
    let on_msg = move |env: &Envelope| store.update(|s| ingest(s, env));

    let UseWebSocketReturn { ready_state, open, close, .. } =
        use_websocket_with_options::<ClientMsg, Envelope, JsonSerdeCodec, _, _>(
            &url,
            UseWebSocketOptions::default()
                .immediate(true)
                .reconnect_limit(ReconnectLimit::Infinite)
                .reconnect_interval(2000)
                .on_message(on_msg),
        );

    // Stash open/close for the idle wiring (Task 6) via context.
    provide_context(IdleControls {
        open: std::sync::Arc::new(open),
        close: std::sync::Arc::new(close),
    });
    provide_context(Session { store, ready: ready_state, locked });

    // Idle re-auth. Override window via ?idleMs= for tests (mirrors Phase 2).
    let idle_ms = window()
        .location()
        .search()
        .ok()
        .and_then(|s| {
            web_sys::UrlSearchParams::new_with_str(&s).ok()
                .and_then(|p| p.get("idleMs"))
        })
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(5 * 60 * 1000);

    let UseIdleReturn { idle, .. } = use_idle(idle_ms);

    // When idle flips true: drop the socket (intentional close => no
    // auto-reconnect) and raise the lock overlay.
    let ctrl_close = use_context::<IdleControls>().expect("IdleControls").close;
    Effect::new(move |_| {
        if idle.get() {
            (ctrl_close)();
            locked.set(true);
        }
    });

    view! {
        <div class="screen">
            <AppBar/>
            {move || match store.get().session.map(|m| m.mode) {
                Some(Mode::Terminal) => view! {
                    <div class="tplaceholder">
                        "Terminal-mode session — the VT pane renders in R5."
                    </div>
                }.into_any(),
                // Rich (or before the session event arrives): show the feed.
                _ => view! { <Feed/> }.into_any(),
            }}
            <LockOverlay/>
        </div>
    }
}

#[derive(Clone)]
struct IdleControls {
    open: std::sync::Arc<dyn Fn() + Send + Sync>,
    close: std::sync::Arc<dyn Fn() + Send + Sync>,
}

#[component]
fn AppBar() -> impl IntoView {
    let sess = use_context::<Session>().expect("Session ctx");
    let selected = use_context::<Selected>().expect("Selected ctx").0;

    let title = move || {
        sess.store
            .get()
            .session
            .map(|m| m.name)
            .unwrap_or_else(|| "…".into())
    };
    // One Memo so `ready`/`locked` are read once per change; both the class and
    // the label pull the cached (text, class) pair.
    let pill = Memo::new(move |_| conn_label(sess.ready.get(), sess.locked.get()));

    view! {
        <div class="appbar">
            <button class="nav" on:click=move |_| selected.set(None)>"‹"</button>
            <span class="title">{title}</span>
            <span class=move || format!("conn {}", pill.get().1)>
                <span class="led"></span>{move || pill.get().0}
            </span>
        </div>
    }
}

#[component]
fn Feed() -> impl IntoView {
    let sess = use_context::<Session>().expect("Session ctx");
    let items = move || sess.store.get().items;

    view! {
        <div class="console">
            <For each=items key=|i: &FeedItem| i.key let:item>
                {match item.kind {
                    FeedKind::Prompt { text } => view! {
                        <div class="feed-line"><span class="prm">"› "</span>{text}</div>
                    }.into_any(),
                    FeedKind::Output { text } => view! {
                        <div class="feed-line out">{text}</div>
                    }.into_any(),
                }}
            </For>
        </div>
    }
}

#[component]
fn LockOverlay() -> impl IntoView {
    let sess = use_context::<Session>().expect("Session ctx");
    let open = use_context::<IdleControls>().expect("IdleControls").open;
    let locked = sess.locked;
    view! {
        <Show when=move || locked.get() fallback=|| ()>
            <div class="overlay"><div class="box">
                <div class="ovmsg">"Locked — tap Resume to reconnect"</div>
                <button class="ovbtn" on:click={
                    // Clone open so the handler is Fn, not FnOnce.
                    let open = open.clone();
                    move |_| {
                        open.clone()(); // reopen the socket
                        locked.set(false);
                    }
                }>"Resume"</button>
            </div></div>
        </Show>
    }
}
