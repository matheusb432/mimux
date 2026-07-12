//! App shell: the root component, the shared navigation contracts, and the
//! persistent chrome. App routes off a [`Route`] signal to the Summary picker /
//! session views (the `summary` slice), the Terminal picker/view, Files, and
//! Settings, and keeps the bottom [`TabBar`] mounted across route changes. The
//! feature screens live in their own slices; this module owns only the shell and
//! the context types (`Nav`/`OpenTerms`/`TermInput`) the slices read.

use std::{collections::HashMap, rc::Rc};

use leptos::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;
use wire::Mode;

use crate::{
    files::{FilesCwd, FilesView},
    input::{Modifier, keybar::PaletteOpen},
    settings::{Settings, TabProfileSettings, TerminalSettings},
    summary::{Picker, SessionView},
    terminal::{TerminalPicker, TerminalView},
    terminal_settings::provide_terminal_settings,
    theme::provide_theme,
    toasts::{ToastLayer, provide_toasts},
};

type TermSendFn = SendWrapper<Rc<dyn Fn(&[u8])>>;
type TermScrollFn = SendWrapper<Rc<dyn Fn(i32)>>;
type TermFocusFn = SendWrapper<Rc<dyn Fn()>>;
type TermDimsFn = SendWrapper<Rc<dyn Fn() -> (u16, u16)>>;
type TermMouseFn = SendWrapper<Rc<dyn Fn() -> crate::input::mouse::MouseTracking>>;

/// The single navigation destination. One enum makes the three screens mutually
/// exclusive at the type level (vs. an ad-hoc `Option`/flag pair).
#[derive(Clone, PartialEq)]
pub(crate) enum Route {
    Picker,
    Session {
        name: String,
        mode: Mode,
    },
    Settings,
    TerminalSettings,
    TabProfileSettings,
    /// Read-only file browser over the box's filesystem.
    Files,
    /// Terminal picker: list live zellij sessions + repos.
    TermPicker,
    /// Raw PTY terminal view for the named zellij session, optionally opened
    /// in `cwd` (launches a new window when Some; attaches when None).
    Term {
        name: String,
        cwd: Option<String>,
    },
}

/// The active route, shared down the tree so any screen can navigate.
#[derive(Clone, Copy)]
pub(crate) struct Nav(pub RwSignal<Route>);

/// The screen the shared Settings route should return to when dismissed.
#[derive(Clone, Copy)]
pub(crate) struct SettingsReturn(pub RwSignal<Route>);

pub(crate) fn open_settings(
    nav: RwSignal<Route>,
    settings_return: RwSignal<Route>,
    return_to: Route,
) {
    settings_return.set(return_to);
    nav.set(Route::Settings);
}

/// The terminal sessions the user has opened, in tab order. Shared down the tree
/// so the terminal-session tab bar can quick-switch between them. Each entry is a
/// zellij session name; selecting one re-attaches via `Route::Term` (the active
/// route mounts a single `TerminalView`, so switching never multiplexes panes).
#[derive(Clone, Copy)]
pub(crate) struct OpenTerms(pub RwSignal<Vec<String>>);

/// Live display labels for open terminal tabs, keyed by tab identity
/// (`Route::Term.name`). A plain shell's entry tracks its active directory,
/// pushed as `cwd` frames; profile/attach tabs have no entry and fall back to
/// their identity string.
#[derive(Clone, Copy)]
pub(crate) struct TermLabels(pub RwSignal<HashMap<String, String>>);

/// Shared handle to the active PTY terminal's input side. The mounted
/// `TerminalView` registers `send`/`scroll` and clears them on teardown; the
/// keybar and palette read them to inject bytes / page scrollback / restore
/// terminal focus. `armed` holds the sticky modifier awaiting its next key.
#[derive(Clone, Copy)]
pub(crate) struct TermInput {
    pub send: RwSignal<Option<TermSendFn>>,
    pub scroll: RwSignal<Option<TermScrollFn>>,
    pub focus: RwSignal<Option<TermFocusFn>>,
    pub armed: RwSignal<Option<Modifier>>,
    /// Scroll the active terminal by whole wheel ticks via SGR mouse reporting
    /// (negative = up). Works inside zellij's alt-screen, unlike `scroll`.
    pub scroll_wheel: RwSignal<Option<TermScrollFn>>,
    /// Active terminal grid size `(cols, rows)`, for touch-to-cell mapping.
    pub dims: RwSignal<Option<TermDimsFn>>,
    /// The server's mode frame for the active bridge: `None` unknown (not yet
    /// received), `Some(true)` a multiplexer attach (close = detach, harmless),
    /// `Some(false)` a plain shell (close kills it). Drives the close-tab
    /// confirmation in `TermTabs`.
    pub attach_mode: RwSignal<Option<bool>>,
    /// Reads whether the active terminal's foreground program has mouse
    /// tracking on. `None` until a terminal mounts; the tap handler consults it
    /// so a plain shell never gets an SGR click leaked into it.
    pub mouse_tracking: RwSignal<Option<TermMouseFn>>,
}

#[component]
pub fn App() -> impl IntoView {
    provide_toasts();
    provide_theme();
    provide_terminal_settings();
    crate::tab_profiles::provide_tab_profiles();
    let route = RwSignal::new(initial_route());
    provide_context(Nav(route));
    provide_context(SettingsReturn(RwSignal::new(Route::Picker)));
    provide_context(OpenTerms(RwSignal::new(Vec::<String>::new())));
    provide_context(TermLabels(RwSignal::new(HashMap::new())));
    provide_context(FilesCwd(RwSignal::new(None)));
    provide_context(TermInput {
        send: RwSignal::new(None),
        scroll: RwSignal::new(None),
        focus: RwSignal::new(None),
        armed: RwSignal::new(None),
        scroll_wheel: RwSignal::new(None),
        dims: RwSignal::new(None),
        attach_mode: RwSignal::new(None),
        mouse_tracking: RwSignal::new(None),
    });
    provide_context(PaletteOpen(RwSignal::new(false)));
    install_keyboard_offset();

    view! {
        <div id="app">
            {move || match route.get() {
                Route::Picker => view! { <Picker /> }.into_any(),
                Route::Session { name, mode } => {
                    view! { <SessionView name=name mode=mode /> }.into_any()
                }
                Route::Settings => view! { <Settings /> }.into_any(),
                Route::TerminalSettings => view! { <TerminalSettings /> }.into_any(),
                Route::TabProfileSettings => view! { <TabProfileSettings /> }.into_any(),
                Route::Files => view! { <FilesView /> }.into_any(),
                Route::TermPicker => view! { <TerminalPicker /> }.into_any(),
                Route::Term { name, cwd } => view! { <TerminalView name=name cwd=cwd /> }.into_any(),
            }}
            {move || {
                if matches!(route.get(), Route::Term { .. }) {
                    ().into_any()
                } else {
                    view! { <TabBar /> }.into_any()
                }
            }} <ToastLayer />
        </div>
    }
}

/// The boot route: `?term=<name>` opens that PTY directly; otherwise the
/// terminal picker (Terminal is the app's primary/default tab).
fn initial_route() -> Route {
    web_sys::window()
        .and_then(|w| w.location().search().ok())
        .and_then(|s| web_sys::UrlSearchParams::new_with_str(&s).ok())
        .and_then(|p| p.get("term"))
        .filter(|n| !n.is_empty())
        .map_or(Route::TermPicker, |name| Route::Term { name, cwd: None })
}

/// Keep a `--kb` CSS variable on `:root` equal to the soft keyboard's height,
/// derived from the `VisualViewport`, so bottom-docked chrome rides above it.
fn install_keyboard_offset() {
    use wasm_bindgen::closure::Closure;
    let Some(win) = web_sys::window() else { return };
    let Some(vv) = win.visual_viewport() else {
        set_keyboard_metrics(0.0);
        return;
    };
    let win2 = win.clone();
    let vv2 = vv.clone();
    let update = Closure::<dyn FnMut()>::new(move || {
        let kb = (win2
            .inner_height()
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            - vv2.height()
            - vv2.offset_top())
        .max(0.0);
        set_keyboard_metrics(kb);
    });
    let _ = vv.add_event_listener_with_callback("resize", update.as_ref().unchecked_ref());
    let _ = vv.add_event_listener_with_callback("scroll", update.as_ref().unchecked_ref());
    update.forget(); // lives for the app's lifetime
}

fn set_keyboard_metrics(kb: f64) {
    let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let _ = root.style().set_property("--kb", &format!("{kb}px"));
    let state = if kb > 64.0 { "open" } else { "closed" };
    let _ = root.set_attribute("data-keyboard", state);
}

/// Persistent bottom tab bar. Always rendered inside `#app` so it survives
/// route changes. Active tab derives from the current `Route`.
#[component]
fn TabBar() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;

    let summary_active = move || matches!(nav.get(), Route::Picker | Route::Session { .. });
    let term_active = move || matches!(nav.get(), Route::TermPicker | Route::Term { .. });
    let files_active = move || matches!(nav.get(), Route::Files);

    view! {
        <nav class="tabbar fixed bottom-0 left-0 right-0 z-10 flex bg-surface border-t border-line pb-[env(safe-area-inset-bottom,0px)]">
            <button
                class="flex-1 flex items-center justify-center px-2 pt-2.5 pb-3 text-[10.5px] font-bold tracking-[0.08em] uppercase bg-transparent border-0 cursor-pointer transition-colors duration-150"
                class:text-accent=move || term_active()
                class:text-dim=move || !term_active()
                on:click=move |_| nav.set(Route::TermPicker)
            >
                "Terminal"
            </button>
            <button
                class="flex-1 flex items-center justify-center px-2 pt-2.5 pb-3 text-[10.5px] font-bold tracking-[0.08em] uppercase bg-transparent border-0 cursor-pointer transition-colors duration-150"
                class:text-accent=move || files_active()
                class:text-dim=move || !files_active()
                on:click=move |_| nav.set(Route::Files)
            >
                "Files"
            </button>
            <button
                class="flex-1 flex items-center justify-center px-2 pt-2.5 pb-3 text-[10.5px] font-bold tracking-[0.08em] uppercase bg-transparent border-0 cursor-pointer transition-colors duration-150"
                class:text-accent=move || summary_active()
                class:text-dim=move || !summary_active()
                on:click=move |_| nav.set(Route::Picker)
            >
                "Summary"
            </button>
        </nav>
    }
}
