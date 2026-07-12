//! Terminal picker and terminal view components.
//!
//! `TerminalPicker` renders the merged `visible_tabs` model (active profile's
//! tabs plus any open ad-hoc shells) and a single "+ new shell" action that
//! opens a fresh login shell in `$HOME`. `TerminalView` mounts an xterm.js
//! renderer and drives it with a raw WebSocket PTY bridge.

mod gestures;
pub mod render;
pub mod roller;
pub mod tabs;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use js_sys::Uint8Array;
use leptos::{prelude::*, task::spawn_local};
use render::{TermTheme, TerminalConfig, TerminalRenderer, make_renderer};
use send_wrapper::SendWrapper;
use transport::protocol::{ServerText, TermServerMsg, decode_server_text};
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::MessageEvent;
use wire::ClientMsg;

use crate::{
    app::{Nav, OpenTerms, Route, SettingsReturn, TermInput, TermLabels, open_settings},
    conn::{BinarySink, Conn, ConnConfig, ConnHandle},
    input::{
        keybar::PaletteOpen,
        mouse::{CellRect, Gesture, MouseButton, classify, sgr_mouse, touch_to_cell},
    },
    shared::ui::{AppBar, EmptyState, Eyebrow, HeaderIconButton, NavRow, ScreenBody},
    tab_profiles::TabProfilesCtx,
    terminal::gestures::use_session_swipe,
    terminal_settings::TerminalSettingsCtx,
    transport::term_ws_url,
};

type Teardown = Box<dyn FnOnce()>;
type TeardownHolder = Rc<RefCell<Option<Teardown>>>;

/// Resolve Maple Mono before mounting: xterm measures glyph cell-width at
/// `open()`, so mounting before the webfont loads locks a wrong cell width
/// (visible as spacing drift). Best-effort — returns on any failure so a
/// missing font never hangs the mount.
async fn await_terminal_font() {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    // load() returns a Promise directly; await it best-effort (reject → Err discarded).
    let _ = wasm_bindgen_futures::JsFuture::from(doc.fonts().load("1em 'Maple Mono'")).await;
}

/// One merged terminal surface: the active profile's tabs plus any open ad-hoc
/// shells (the same `visible_tabs` model the in-terminal strip uses), and a
/// single "+ new shell" action that opens a fresh login shell in `$HOME`.
#[component]
pub fn TerminalPicker() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let settings_return = use_context::<SettingsReturn>()
        .expect("SettingsReturn ctx")
        .0;
    let tab_profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let open = use_context::<OpenTerms>().expect("OpenTerms ctx").0;
    let labels = use_context::<TermLabels>().expect("TermLabels ctx").0;

    let visible = move || {
        let profile_tabs = active_profile_tab_names(tab_profiles.config.get());
        tabs::visible_tabs(profile_tabs.as_deref(), &open.get())
    };
    let label_for = move |id: String| labels.get().get(&id).cloned().unwrap_or(id);
    // Seed "~" so the tab reads home until the first cwd frame, instead of
    // flashing the raw shell id. Declared outside `view!` — leptosfmt drops
    // comments it reformats inside a macro body.
    let on_new_shell = move |_| {
        let id = new_shell_name();
        labels.update(|m| {
            m.insert(id.clone(), "~".to_string());
        });
        nav.set(Route::Term {
            name: id,
            cwd: None,
        });
    };

    view! {
        <div class="screen">
            <AppBar title="Terminal">
                <div class="ml-auto flex items-center gap-1">
                    <HeaderIconButton
                        aria_label="Settings"
                        on_click=Callback::new(move |()| {
                            open_settings(nav, settings_return, Route::TermPicker);
                        })
                    >
                        <span class="text-[18px] leading-none">"\u{2699}"</span>
                    </HeaderIconButton>
                </div>
            </AppBar>
            <ScreenBody>
                <Eyebrow>"tabs"</Eyebrow>
                {move || {
                    if visible().is_empty() {
                        view! { <EmptyState>"no tabs yet — open a new shell below"</EmptyState> }
                            .into_any()
                    } else {
                        view! {
                            <For each=visible key=|t| (t.name.clone(), t.is_open) let:tab>
                                {
                                    let target = tab.name.clone();
                                    let id = tab.name.clone();
                                    let tab_name_attr = id.clone();
                                    view! {
                                        <button
                                            class="sess-row block w-full text-left cursor-pointer text-inherit [font:inherit] border border-line rounded-[10px] bg-surface py-2.5 px-3 mb-2"
                                            data-tab-name=tab_name_attr
                                            on:click=move |_| {
                                                nav.set(Route::Term {
                                                    name: target.clone(),
                                                    cwd: None,
                                                });
                                            }
                                        >
                                            <NavRow>
                                                <h3 class="text-[13.5px] font-semibold tracking-[-0.01em]">
                                                    {
                                                        let id = id.clone();
                                                        move || label_for(id.clone())
                                                    }
                                                </h3>
                                            </NavRow>
                                        </button>
                                    }
                                }
                            </For>
                        }
                            .into_any()
                    }
                }}
                <button
                    class="w-full bg-surface border border-dashed border-line rounded-xl text-dim cursor-pointer text-[13px] font-semibold py-[13px] px-3.5 text-center hover:text-text hover:border-accent"
                    on:click=on_new_shell
                >
                    "+ new shell"
                </button>
            </ScreenBody>
        </div>
    }
}

/// A fresh ad-hoc shell identity from the platform RNG. `Math::random()`'s bits
/// are reinterpreted losslessly by `AdHocShellId::from_bits` — no `as` cast.
fn new_shell_name() -> String {
    tabs::AdHocShellId::from_bits(js_sys::Math::random().to_bits()).into_name()
}

/// The active profile's current tab list, if any profile is active — the
/// shared lookup behind both the auto-grow effect (`TerminalView`) and the
/// fixed-vs-ad-hoc close control (`TermTabs`).
fn active_profile_tab_names(config: Option<wire::TabProfilesConfig>) -> Option<Vec<String>> {
    let cfg = config?;
    let active = cfg.active_profile?;
    cfg.profiles
        .into_iter()
        .find(|p| p.name == active)
        .map(|p| p.tabs)
}

/// Slim, non-scrolling header for the PTY view: back + session name, and the
/// gesture surface — horizontal drag cycles sessions, downward drag hides the
/// soft keyboard. (The keybar and tab strip scroll horizontally, so the swipe
/// can't live on them.)
#[component]
fn TermAppBar(active: String) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let palette = use_context::<PaletteOpen>().expect("PaletteOpen ctx").0;
    let bar = NodeRef::<leptos::html::Div>::new();
    use_session_swipe(bar, active.clone());

    view! {
        <AppBar
            title=active.clone()
            back_label="Terminal sessions"
            on_back=Callback::new(move |()| nav.set(Route::TermPicker))
            node_ref=bar
        >
            <div class="ml-auto flex items-center gap-1">
                <TerminalOptionsMenu nav=nav />
                <button
                    class="grid place-items-center bg-transparent border-0 cursor-pointer text-accent text-base font-light leading-none min-w-8 min-h-8"
                    aria-label="Command palette"
                    on:click=move |_| palette.set(true)
                >
                    "\u{2318}"
                </button>
            </div>
        </AppBar>
    }
}

#[component]
fn TerminalOptionsMenu(nav: RwSignal<Route>) -> impl IntoView {
    let open = RwSignal::new(false);

    view! {
        <div class="relative">
            <HeaderIconButton
                aria_label="Terminal options"
                on_click=Callback::new(move |()| open.update(|is_open| *is_open = !*is_open))
                class="grid place-items-center bg-transparent border-0 cursor-pointer text-accent leading-none min-w-8 min-h-8 rounded-[9px] hover:bg-surface focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            >
                <span class="text-[22px] leading-none">"\u{22EE}"</span>
            </HeaderIconButton>
            {move || {
                if open.get() {
                    view! {
                        <div class="absolute right-0 top-[calc(100%+6px)] z-20 min-w-36 overflow-hidden rounded-lg border border-line bg-surface shadow-[0_12px_28px_rgba(0,0,0,0.35)]">
                            <button
                                type="button"
                                class="block w-full bg-transparent border-0 text-left text-text [font:inherit] text-[13px] font-semibold py-2.5 px-3.5 cursor-pointer hover:bg-surface2"
                                on:click=move |_| {
                                    open.set(false);
                                    nav.set(Route::Picker);
                                }
                            >
                                "Summary"
                            </button>
                        </div>
                    }
                        .into_any()
                } else {
                    ().into_any()
                }
            }}
        </div>
    }
}

/// Mounts an xterm.js terminal renderer and bridges a raw WebSocket PTY stream.
///
/// PTY output (server→client) arrives as binary WebSocket frames and is piped
/// into the renderer via `TerminalRenderer::write`. Keystrokes (client→server)
/// flow through `TerminalRenderer::on_input` → WS binary frames.
///
/// An initial `{"type":"resize","cols":c,"rows":r}` text frame is sent once
/// the terminal has fitted itself to the container, decoded server-side via
/// the shared `wire::ClientMsg` control-frame vocabulary.
#[component]
#[expect(
    clippy::too_many_lines,
    reason = "Leptos terminal screen owns the tab registration and view chrome boundary"
)]
pub fn TerminalView(name: String, cwd: Option<String>) -> impl IntoView {
    let node: NodeRef<leptos::html::Div> = NodeRef::new();
    let terminal_settings = use_context::<TerminalSettingsCtx>().expect("TerminalSettingsCtx");

    // Register this session as an open tab once mounted (deduped), and — if a
    // profile is active and doesn't already pin this tab — persist it as a
    // new fixed tab (auto-grow). Runs in an Effect so it never writes a
    // signal mid-render of the route match.
    let open_terms = use_context::<OpenTerms>().expect("OpenTerms ctx").0;
    let tab_profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let reg_ti = use_context::<TermInput>().expect("TermInput ctx");
    let reg_name = name.clone();
    Effect::new(move |_| {
        let reg_name = reg_name.clone();
        open_terms.update(|t| {
            tabs::open_tab(t, &reg_name);
        });
        // Auto-grow the active profile — ONLY for an attach (zellij) tab. Reads
        // `attach_mode` so it re-runs when the mode frame lands; a raw shell
        // (`Some(false)`) or unresolved tab (`None`) is never persisted.
        if reg_ti.attach_mode.get() == Some(true) {
            let active_tabs = active_profile_tab_names(tab_profiles.config.get());
            if tabs::needs_persist(active_tabs.as_deref(), &reg_name) {
                tab_profiles.ensure_tab_persisted.run(reg_name.clone());
            }
        }
    });

    // Separate clone for TermAppBar; each view! consumer needs its own.
    let active_name_bar = name.clone();
    let active_name_tabs = name.clone();

    // Fires once when the div is mounted (node transitions None → Some).
    // `name` and `cwd` are moved in; `node` is Copy so the view! macro below
    // also retains it.
    Effect::new(move |_| {
        let Some(el) = node.get() else { return };

        // One-shot: terminal chrome + ANSI from the stored terminal theme.
        // `Default` derives chrome from the shell's resolved CSS vars and
        // leaves the ANSI ramp to xterm; a colorful theme is fully specified.
        let stored = terminal_settings.settings.get_untracked();
        let font_size = stored.font_size();
        let theme = match render::palette::colors_for(stored.terminal_theme()) {
            Some(p) => TermTheme::from_palette(&p),
            None => TermTheme::from_root_vars(),
        };
        let cfg = TerminalConfig::new(theme, font_size);

        let name = name.clone();
        let cwd = cwd.clone();

        // Cleanup is registered NOW (sync, on the reactive owner); the async
        // mount fills `holder`, and teardown runs whatever it finds. `alive`
        // guards against the component disposing before the font resolves.
        let holder: TeardownHolder = Rc::new(RefCell::new(None));
        let alive = Rc::new(Cell::new(true));
        on_cleanup({
            // on_cleanup requires Send+Sync; SendWrapper satisfies that bound
            // and panics at runtime if crossed to another thread (wasm: never).
            let sw_holder = SendWrapper::new(Rc::clone(&holder));
            let sw_alive = SendWrapper::new(Rc::clone(&alive));
            move || {
                sw_alive.set(false);
                if let Some(teardown) = sw_holder.borrow_mut().take() {
                    teardown();
                }
            }
        });

        let term_input = use_context::<TermInput>().expect("TermInput ctx");
        let labels = use_context::<TermLabels>().expect("TermLabels ctx").0;
        let holder_fill = Rc::clone(&holder);
        let alive_fill = Rc::clone(&alive);
        spawn_local(async move {
            await_terminal_font().await;
            if !alive_fill.get() {
                return; // disposed before the font resolved — nothing to mount
            }
            let teardown = mount_terminal(&el, &cfg, &name, cwd.as_deref(), term_input, labels);
            if alive_fill.get() {
                *holder_fill.borrow_mut() = Some(teardown);
            } else {
                teardown(); // disposed during mount — tear down immediately
            }
        });
    });

    let ti = use_context::<TermInput>().expect("TermInput ctx");
    // Touch state: (start_x, start_y), fingers at start. Scrollback only moves
    // through the analog roller now (SSH-0058) — the terminal host itself only
    // needs enough touch tracking to classify a tap.
    let touch_start = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
    let touch_fingers = Rc::new(Cell::new(0usize));

    let on_touchstart = {
        let touch_start = touch_start.clone();
        let touch_fingers = touch_fingers.clone();
        move |ev: web_sys::TouchEvent| {
            let n = ev.touches().length() as usize;
            touch_fingers.set(n);
            if let Some(t) = ev.touches().get(0) {
                touch_start.set((f64::from(t.client_x()), f64::from(t.client_y())));
            }
            if n >= 2 {
                ev.prevent_default();
            }
        }
    };

    let on_touchend = {
        let touch_start = touch_start.clone();
        let touch_fingers = touch_fingers.clone();
        move |ev: web_sys::TouchEvent| {
            let fingers = touch_fingers.get();
            let Some(t) = ev.changed_touches().get(0) else {
                return;
            };
            let end = (f64::from(t.client_x()), f64::from(t.client_y()));
            if let Gesture::Tap { x, y } = classify(fingers, touch_start.get(), end, 10.0) {
                use crate::input::mouse::MouseTracking;
                let (cols, rows) = current_dims(ti);
                let rect = host_rect(&node);
                let (col, row) = touch_to_cell(x, y, rect, cols, rows);
                let tracking = ti
                    .mouse_tracking
                    .get_untracked()
                    .map_or(MouseTracking::Inactive, |f| (f)());
                if tracking.reports_enabled()
                    && let Some(send) = ti.send.get_untracked()
                {
                    (send)(&sgr_mouse(MouseButton::Left, col, row, true));
                    (send)(&sgr_mouse(MouseButton::Left, col, row, false));
                }
                if let Some(f) = ti.focus.get_untracked() {
                    (f)();
                }
            }
        }
    };

    view! {
        <div class="screen terminal-screen">
            <TermAppBar active=active_name_bar />
            <div
                node_ref=node
                class="termhost flex-1 min-h-0 overflow-hidden touch-none"
                on:touchstart=on_touchstart
                on:touchend=on_touchend
            ></div>
            <div class="flex flex-col flex-none bg-surface border-t border-line">
                <TermTabs active=active_name_tabs />
                <crate::input::keybar::Keybar />
            </div>
            <crate::input::palette::CommandPalette />
            {move || {
                if terminal_settings.settings.get().scroll_roller().is_enabled() {
                    view! { <crate::terminal::roller::ScrollRoller /> }.into_any()
                } else {
                    ().into_any()
                }
            }}
        </div>
    }
}

/// Returns the host element's bounding rect as a [`CellRect`], or a zero rect
/// if the node is not yet mounted.
fn host_rect(node: &NodeRef<leptos::html::Div>) -> CellRect {
    node.get_untracked().map_or(
        CellRect {
            left: 0.0,
            top: 0.0,
            width: 0.0,
            height: 0.0,
        },
        |el| {
            let r = el.get_bounding_client_rect();
            CellRect {
                left: r.left(),
                top: r.top(),
                width: r.width(),
                height: r.height(),
            }
        },
    )
}

/// Returns the active terminal grid dimensions `(cols, rows)`, or `(1, 1)` if
/// the terminal is not yet mounted.
fn current_dims(ti: TermInput) -> (u16, u16) {
    ti.dims.get_untracked().map_or((1, 1), |f| (f)())
}

/// Horizontal quick-switch strip over the open terminal sessions. `active` is the
/// session the surrounding `TerminalView` is attached to. Selecting another tab
/// navigates to its `Route::Term` (`cwd: None` → attach, never relaunch), which
/// remounts a single `TerminalView` — the attach is independent and there is
/// never more than one live PTY socket. The `+` opens the picker for a new one.
/// Profile tabs stay in the profile's saved order, including pinned entries
/// that are not currently open. The active tab's close button asks for
/// confirmation when the server's mode frame ([`TermInput::attach_mode`])
/// reads `Some(false)` — a plain shell, where closing kills the process —
/// and closes instantly otherwise: `None`/unknown, `Some(true)` (a
/// multiplexer attach, where closing only detaches), or any non-active tab
/// (never has a live PTY — the single-socket invariant above).
#[component]
fn TermTabs(active: String) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let open = use_context::<OpenTerms>().expect("OpenTerms ctx").0;
    let ti = use_context::<TermInput>().expect("TermInput ctx");
    let labels = use_context::<TermLabels>().expect("TermLabels ctx").0;
    let label_for = move |id: String| labels.get().get(&id).cloned().unwrap_or(id);
    let tab_profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let active_profile_tabs = move || active_profile_tab_names(tab_profiles.config.get());
    let visible_tabs = move || {
        let profile_tabs = active_profile_tabs();
        tabs::visible_tabs(profile_tabs.as_deref(), &open.get())
    };

    view! {
        <nav class="termtabs flex items-stretch gap-1 flex-none overflow-x-auto py-[5px] px-1.5 [-webkit-overflow-scrolling:touch]">
            <For each=visible_tabs key=|tab| (tab.name.clone(), tab.is_open) let:tab>
                {
                    let nm = tab.name;
                    let is_open = tab.is_open;
                    let is_active = nm == active;
                    let switch_to = nm.clone();
                    let to_close = nm.clone();
                    let do_close = move |to_close: String| {
                        let next = tabs::next_active(&open.get(), &to_close);
                        spawn_local(async move {
                            open.update(|t| tabs::close_tab(t, &to_close));
                            labels
                                .update(|m| {
                                    m.remove(&to_close);
                                });
                            if is_active {
                                match next {
                                    Some(n) => nav.set(Route::Term { name: n, cwd: None }),
                                    None => nav.set(Route::TermPicker),
                                }
                            }
                        });
                    };
                    // Compute the focus target from the CURRENT list, then
                    // defer the list mutation + navigation onto the microtask
                    // queue. Doing them synchronously here disposes this very
                    // button's reactive scope (and, on nav, the whole
                    // TerminalView) mid-handler — reentrant self-dispose that
                    // panics. `spawn_local` lets the handler unwind first.
                    // Copy closure (only Copy captures: `nav`/`open` are RwSignal,
                    // `is_active` is bool) — safe to call from either reactive
                    // branch below without an explicit clone.
                    view! {
                        <div
                            data-terminal-tab=""
                            data-tab-name=nm.clone()
                            class=if is_active {
                                "flex items-center flex-none max-w-40 bg-bg border border-accent rounded-lg pl-3"
                            } else if is_open {
                                "flex items-center flex-none max-w-40 bg-bg border border-line rounded-lg pl-3"
                            } else {
                                "flex items-center flex-none max-w-40 bg-transparent border border-dashed border-line rounded-lg pl-3"
                            }
                        >
                            {if is_open {
                                view! {
                                    <button
                                        class=if is_active {
                                            "bg-transparent border-0 text-accent cursor-pointer text-xs font-semibold pt-[7px] pr-1.5 pb-[7px] pl-0.5 max-w-[118px] whitespace-nowrap overflow-hidden text-ellipsis"
                                        } else {
                                            "bg-transparent border-0 text-dim cursor-pointer text-xs font-semibold pt-[7px] pr-1.5 pb-[7px] pl-0.5 max-w-[118px] whitespace-nowrap overflow-hidden text-ellipsis"
                                        }
                                        on:click=move |_| {
                                            nav.set(Route::Term {
                                                name: switch_to.clone(),
                                                cwd: None,
                                            });
                                        }
                                    >
                                        {
                                            let id = nm.clone();
                                            move || label_for(id.clone())
                                        }
                                    </button>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <button
                                        class="bg-transparent border-0 text-faint cursor-pointer text-xs font-semibold pt-[7px] pr-3 pb-[7px] pl-0.5 max-w-[132px] whitespace-nowrap overflow-hidden text-ellipsis hover:text-dim"
                                        aria-label=format!("Open pinned tab {nm}")
                                        on:click=move |_| {
                                            nav.set(Route::Term {
                                                name: switch_to.clone(),
                                                cwd: None,
                                            });
                                        }
                                    >
                                        {
                                            let id = nm.clone();
                                            move || label_for(id.clone())
                                        }
                                    </button>
                                }
                                    .into_any()
                            }}
                            {if is_open {
                                let to_close = to_close.clone();
                                // Reactive: `attach_mode` (unlike the other row
                                // fields above) can flip after this row is first
                                // built, once the server's mode frame lands — so
                                // the confirm-vs-instant choice has to re-run on
                                // read, not bake in at render time. Non-active
                                // tabs never have a live PTY (single-socket
                                // invariant), so instant close stays correct for
                                // them regardless of what `attach_mode` reads.
                                view! {
                                    {move || {
                                        let to_close = to_close.clone();
                                        if is_active && ti.attach_mode.get() == Some(false) {
                                            view! {
                                                <ConfirmCloseButton
                                                    name=to_close
                                                    on_confirm=Callback::new(do_close)
                                                />
                                            }
                                                .into_any()
                                        } else {
                                            view! {
                                                <button
                                                    class="bg-transparent border-0 text-faint cursor-pointer text-[15px] leading-none py-2 px-3 hover:text-text"
                                                    aria-label="Close terminal tab"
                                                    on:click=move |_| do_close(to_close.clone())
                                                >
                                                    "×"
                                                </button>
                                            }
                                                .into_any()
                                        }
                                    }}
                                }
                                    .into_any()
                            } else {
                                ().into_any()
                            }}
                        </div>
                    }
                }
            </For>
            <button
                class="flex-none bg-bg border border-dashed border-line rounded-lg text-dim cursor-pointer text-base font-semibold py-0 px-[13px] hover:text-text hover:border-accent"
                aria-label="Open another terminal"
                on:click=move |_| nav.set(Route::TermPicker)
            >
                "+"
            </button>
        </nav>
    }
}

#[component]
fn ConfirmCloseButton(name: String, on_confirm: Callback<String>) -> impl IntoView {
    let confirming = RwSignal::new(false);

    view! {
        <>
            <button
                class="bg-transparent border-0 text-faint cursor-pointer text-[15px] leading-none py-2 px-3 hover:text-danger"
                aria-label="Close terminal tab"
                on:click=move |_| confirming.set(true)
            >
                "×"
            </button>
            {move || {
                if confirming.get() {
                    view! {
                        <div class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20"></div>
                        <div class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                            {
                                let name = name.clone();
                                view! {
                                    <div
                                        class="w-full max-w-[320px] bg-surface border border-line rounded-[14px] p-[18px] shadow-[0_20px_48px_rgba(0,0,0,0.4)]"
                                        role="dialog"
                                        aria-modal="true"
                                    >
                                        <h3 class="text-[15px] font-bold m-0 mb-1">
                                            "Close shell?"
                                        </h3>
                                        <p class="text-[12.5px] text-dim m-0 mb-3.5">
                                            "Closing this tab ends the shell — anything running in it stops."
                                        </p>
                                        <div class="flex gap-2 justify-end">
                                            <button
                                                class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text"
                                                on:click=move |_| confirming.set(false)
                                            >
                                                "Cancel"
                                            </button>
                                            <button
                                                class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-danger border-danger text-bg2"
                                                on:click=move |_| on_confirm.run(name.clone())
                                            >
                                                "Close"
                                            </button>
                                        </div>
                                    </div>
                                }
                            }
                        </div>
                    }
                        .into_any()
                } else {
                    ().into_any()
                }
            }}
        </>
    }
}

/// The wheel handler installed into `TermInput`: routes a wheel delta to SGR
/// reports (mouse tracking on) or local scrollback (off), reading the live mode
/// from the renderer on each call. `send` targets the current socket.
fn wheel_sink(renderer: Rc<dyn TerminalRenderer>, send: BinarySink) -> Rc<dyn Fn(i32)> {
    use crate::input::mouse::{WheelAction, WheelTicks, wheel_action};
    Rc::new(move |delta: i32| {
        let ticks = WheelTicks(delta);
        match wheel_action(renderer.mouse_tracking(), ticks) {
            WheelAction::Idle => {}
            WheelAction::Scrollback(lines) => renderer.scroll_lines(lines),
            WheelAction::Report(ticks) => send_wheel_reports(renderer.as_ref(), &send, ticks),
        }
    })
}

/// Emit the SGR wheel-scroll reports for `ticks` to the terminal over the socket.
fn send_wheel_reports(
    renderer: &dyn TerminalRenderer,
    send: &BinarySink,
    ticks: crate::input::mouse::WheelTicks,
) {
    let (cols, rows) = renderer.dims();
    let bytes = crate::input::mouse::wheel_report_bytes(ticks, cols, rows);
    for _ in 0..ticks.magnitude() {
        send(&bytes);
    }
}

/// The mouse-tracking reader installed into `TermInput` for the tap handler.
fn tracking_sink(
    renderer: Rc<dyn TerminalRenderer>,
) -> Rc<dyn Fn() -> crate::input::mouse::MouseTracking> {
    Rc::new(move || renderer.mouse_tracking())
}

/// Mount the renderer, open the WS PTY bridge, wire keystrokes/resize, and
/// return a teardown closure (the body previously inlined in the Effect).
#[expect(
    clippy::too_many_lines,
    reason = "one browser resource lifecycle owns socket, resize, visibility, input, and teardown"
)]
fn mount_terminal(
    el: &web_sys::Element,
    cfg: &TerminalConfig,
    name: &str,
    cwd: Option<&str>,
    term_input: TermInput,
    labels: RwSignal<std::collections::HashMap<String, String>>,
) -> Box<dyn FnOnce()> {
    const SETTLE_MS: i32 = 120;

    let r: Rc<dyn TerminalRenderer> = Rc::from(make_renderer(cfg));
    r.mount(el.unchecked_ref::<web_sys::Element>());
    r.fit();

    let loc = web_sys::window().expect("no window").location();
    let protocol = loc.protocol().unwrap_or_else(|_| "http:".into());
    let host = loc.host().unwrap_or_default();
    let url = term_ws_url(&protocol, &host, name, cwd);

    // One `ConnCore` drives the whole socket lifecycle now — states,
    // backoff+jitter reconnect, and iOS-suspend recovery all live in the
    // `Conn` driver. iOS can silently drop the connection while the PWA is
    // backgrounded (Low Power Mode) without ever firing `close`; the driver's
    // `visibilitychange`/`pageshow` listeners feed `VisibilityResumed`, and the
    // core proves the stale socket dead and reconnects. Keystrokes always route
    // through `Conn::binary_sink`, which targets the *current* socket, so a
    // reconnect swaps under the renderer without freezing input.
    let attach_mode = term_input.attach_mode;
    let label_id = name.to_string();

    // Decode inbound frames: binary PTY output → renderer; control frames via
    // the shared `decode_server_text`. An idle terminal stays alive only by
    // replying to the server's app-level `Heartbeat` with a `HeartbeatAck`
    // (browser Pongs no longer count for liveness).
    let r_frame = Rc::clone(&r);
    let on_frame = Box::new(move |handle: &ConnHandle, e: &MessageEvent| {
        let data = e.data();
        if let Ok(buf) = data.clone().dyn_into::<js_sys::ArrayBuffer>() {
            r_frame.write(&Uint8Array::new(&buf).to_vec());
            return;
        }
        let Some(text) = data.as_string() else { return };
        match decode_server_text(&text) {
            Some(ServerText::Control(TermServerMsg::Mode { attach })) => {
                attach_mode.set(Some(attach));
            }
            Some(ServerText::Control(TermServerMsg::Cwd { label })) => {
                let id = label_id.clone();
                labels.update(|m| {
                    m.insert(id, label);
                });
            }
            Some(ServerText::Control(TermServerMsg::Heartbeat)) => {
                handle.send_msg(&ClientMsg::HeartbeatAck);
            }
            Some(ServerText::Control(TermServerMsg::Reset)) => {
                // RIS (ESC c): clear screen + scrollback and repaint.
                r_frame.write(b"\x1bc");
            }
            // Rich envelopes have no meaning on the raw terminal socket.
            Some(ServerText::Envelope(_)) | None => {}
        }
    }) as Box<dyn Fn(&ConnHandle, &MessageEvent)>;

    // Re-fit on every (re)connect, not just the first: the container size may
    // have changed while the socket was dead (rotation, keyboard, app resume).
    // Drop any stale attach reading until the fresh mode frame lands — a
    // reattach can resolve differently (a killed session reopened as a plain
    // shell), and the mode frame is the only source of truth.
    let r_open = Rc::clone(&r);
    let on_open = Box::new(move |handle: &ConnHandle| {
        attach_mode.set(None);
        let (cols, rows) = r_open.fit();
        handle.send_msg(&ClientMsg::Resize { cols, rows });
    }) as Box<dyn Fn(&ConnHandle)>;

    let conn = Conn::start(ConnConfig {
        url: Box::new(move || url.clone()),
        on_frame,
        on_open,
        // The raw terminal has no conn pill and no seq cursor.
        on_state: Box::new(|_| {}),
        resume_enabled: false,
    });

    {
        let send_input = conn.binary_sink();
        let armed = term_input.armed;
        r.on_input(Box::new(move |bytes| {
            let (out, next) = crate::input::rewrite(armed.get_untracked(), &bytes);
            if armed.get_untracked() != next {
                armed.set(next);
            }
            send_input(&out);
        }));
    }

    let win_resize = web_sys::window().expect("no window");

    // The soft keyboard's open animation fires a burst of VisualViewport
    // `resize` ticks (one per animation frame, ~15-20 over ~250-300ms on
    // iOS). `fit()` forces a synchronous layout read and mutates xterm's row
    // DOM, so calling it on every tick janks the main thread badly enough on
    // an iPhone 11 that WebKit visibly stutters/flickers the keyboard's own
    // slide-up (SSH-0052). Trailing-debounce the *rest* of the burst — but
    // fit once immediately on the burst's leading tick too: a trailing-only
    // debounce left the row count stale for the whole animation plus
    // SETTLE_MS, long enough that the just-typed cursor row sat clipped
    // under the container shrinking beneath it while the keyboard opened.
    // One extra call at burst-start doesn't reintroduce the per-tick jank —
    // only the tick cadence in between does.
    let r_resize = Rc::clone(&r);
    let conn_resize = conn.clone();
    let fit_now = Rc::new(move || {
        let (cols, rows) = r_resize.fit();
        conn_resize.send_msg(&ClientMsg::Resize { cols, rows });
    });
    let in_burst: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let fit_trailing = Rc::clone(&fit_now);
    let in_burst_trailing = Rc::clone(&in_burst);
    let do_fit = Closure::<dyn FnMut()>::new(move || {
        in_burst_trailing.set(false);
        (fit_trailing)();
    });
    let pending_fit: Rc<Cell<Option<i32>>> = Rc::new(Cell::new(None));
    let win_debounce = win_resize.clone();
    let pending_debounce = Rc::clone(&pending_fit);
    let fit_leading = Rc::clone(&fit_now);
    let onresize = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        if !in_burst.get() {
            in_burst.set(true);
            (fit_leading)();
        }
        if let Some(handle) = pending_debounce.take() {
            win_debounce.clear_timeout_with_handle(handle);
        }
        if let Ok(handle) = win_debounce.set_timeout_with_callback_and_timeout_and_arguments_0(
            do_fit.as_ref().unchecked_ref(),
            SETTLE_MS,
        ) {
            pending_debounce.set(Some(handle));
        }
    });
    win_resize
        .add_event_listener_with_callback("resize", onresize.as_ref().unchecked_ref())
        .expect("add resize listener");

    // The soft keyboard resizes only the *visual* viewport (overlays-content),
    // so window `resize` never fires for it. Re-fit on VisualViewport resize
    // too; app.rs's keyboard-offset listener registered first on this target,
    // so `--kb` (and the screen's keyboard padding) is applied before we fit.
    let vv_resize = win_resize.visual_viewport();
    if let Some(vv) = &vv_resize {
        let _ = vv.add_event_listener_with_callback("resize", onresize.as_ref().unchecked_ref());
    }

    // Register the PTY byte-sink and scroll handle into the shared TermInput
    // context so the keybar/palette can inject input without touching the WS directly.
    {
        term_input
            .send
            .set(Some(SendWrapper::new(conn.binary_sink())));
        let r_scroll = Rc::clone(&r);
        term_input
            .scroll
            .set(Some(SendWrapper::new(Rc::new(move |delta: i32| {
                r_scroll.scroll_pages(delta);
            }) as Rc<dyn Fn(i32)>)));
        let r_focus = Rc::clone(&r);
        term_input.focus.set(Some(SendWrapper::new(Rc::new(move || {
            r_focus.focus();
        }) as Rc<dyn Fn()>)));
        term_input
            .scroll_wheel
            .set(Some(SendWrapper::new(wheel_sink(
                Rc::clone(&r),
                conn.binary_sink(),
            ))));
        let r_dims = Rc::clone(&r);
        term_input.dims.set(Some(SendWrapper::new(
            Rc::new(move || r_dims.dims()) as Rc<dyn Fn() -> (u16, u16)>
        )));
        term_input
            .mouse_tracking
            .set(Some(SendWrapper::new(tracking_sink(Rc::clone(&r)))));
    }

    // Capture Copy signals for the teardown closure.
    let sw_send_clear = term_input.send;
    let sw_scroll_clear = term_input.scroll;
    let sw_focus_clear = term_input.focus;
    let sw_armed_clear = term_input.armed;
    let sw_wheel_clear = term_input.scroll_wheel;
    let sw_dims_clear = term_input.dims;
    let sw_mode_clear = term_input.attach_mode;
    let sw_mouse_clear = term_input.mouse_tracking;

    // SendWrapper satisfies Send bounds on the native/test target while being
    // safe to use on the single-threaded wasm event loop.
    let sw_r = SendWrapper::new(r);
    let sw_conn = SendWrapper::new(conn);
    let sw_win_resize = SendWrapper::new(win_resize);
    let sw_vv_resize = SendWrapper::new(vv_resize);
    let sw_resize = SendWrapper::new(onresize);
    let sw_pending_fit = SendWrapper::new(pending_fit);
    Box::new(move || {
        sw_send_clear.set(None);
        sw_scroll_clear.set(None);
        sw_focus_clear.set(None);
        sw_armed_clear.set(None);
        sw_wheel_clear.set(None);
        sw_dims_clear.set(None);
        sw_mode_clear.set(None);
        sw_mouse_clear.set(None);
        // The driver owns the socket + its listeners (visibility/pageshow) and
        // its reconnect timer: shutdown removes the listeners while their
        // closures are still alive, clears the timer, closes the socket, and
        // drops the closures — the ordering discipline the raw code used.
        sw_conn.shutdown();
        sw_r.dispose();
        // Remove before drop: the browser holds a raw fn ptr into the Closure's
        // trampoline; remove_event_listener must run while that trampoline is
        // still alive. Dropping sw_resize afterward is then safe.
        sw_win_resize
            .remove_event_listener_with_callback("resize", sw_resize.as_ref().unchecked_ref())
            .ok();
        if let Some(vv) = sw_vv_resize.as_ref() {
            vv.remove_event_listener_with_callback("resize", sw_resize.as_ref().unchecked_ref())
                .ok();
        }
        // Cancel a debounced fit still in flight before dropping the closure
        // it targets (`do_fit`, owned inside `sw_resize`'s environment).
        if let Some(handle) = Cell::take(&sw_pending_fit) {
            sw_win_resize.clear_timeout_with_handle(handle);
        }
        drop(sw_pending_fit);
        drop(sw_vv_resize);
        drop(sw_resize);
        drop(sw_conn);
        drop(sw_win_resize);
        drop(sw_r);
    })
}
