//! Root navigation shell and shared terminal UI contexts.
//!
//! Feature modules own their screens; this module owns route selection and persistent chrome.

use std::{collections::HashMap, rc::Rc};

use leptos::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;

use crate::{
    files::{FilesCwd, FilesView},
    input::{Modifier, keybar::PaletteOpen},
    settings::{Settings, TabProfileSettings, TerminalSettings},
    shared::ui::TabBarButton,
    terminal::{TerminalPicker, TerminalView, selection::VisibleCell},
    terminal_settings::provide_terminal_settings,
    theme::provide_theme,
    toasts::{ToastLayer, provide_toasts},
};

type TermSendFn = SendWrapper<Rc<dyn Fn(&[u8])>>;
type TermScrollFn = SendWrapper<Rc<dyn Fn(i32)>>;
type TermFocusFn = SendWrapper<Rc<dyn Fn()>>;
type TermDimsFn = SendWrapper<Rc<dyn Fn() -> (u16, u16)>>;
type TermMouseFn = SendWrapper<Rc<dyn Fn() -> crate::input::mouse::MouseTracking>>;
type TermSelectFn = SendWrapper<Rc<dyn Fn(VisibleCell, VisibleCell)>>;
type TermSelectionTextFn = SendWrapper<Rc<dyn Fn() -> String>>;
type TermClearSelectionFn = SendWrapper<Rc<dyn Fn()>>;

/// Identifies the active screen.
#[derive(Clone, PartialEq)]
pub(crate) enum Route {
    Settings,
    TerminalSettings,
    TabProfileSettings,
    Files,
    /// Terminal profile picker.
    TermPicker,
    /// Terminal identified by tab name, with an optional explicit shell directory.
    Term {
        name: String,
        cwd: Option<String>,
    },
}

/// Shares the active route with feature screens.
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

/// Stores open terminal tab identities in display order.
///
/// Only one [`TerminalView`] mounts at a time.
#[derive(Clone, Copy)]
pub(crate) struct OpenTerms(pub RwSignal<Vec<String>>);

/// Maps a tab identity to its latest server-provided working directory.
///
/// Tabs without a directory frame display their identity.
#[derive(Clone, Copy)]
pub(crate) struct TermLabels(pub RwSignal<HashMap<String, String>>);

/// Exposes the mounted terminal's imperative controls to shared chrome.
///
/// [`TerminalView`] registers each control and clears it during teardown.
#[derive(Clone, Copy)]
pub(crate) struct TermInput {
    pub send: RwSignal<Option<TermSendFn>>,
    pub scroll: RwSignal<Option<TermScrollFn>>,
    pub focus: RwSignal<Option<TermFocusFn>>,
    pub armed: RwSignal<Option<Modifier>>,
    /// Scrolls by signed wheel ticks, including inside alternate-screen programs.
    pub scroll_wheel: RwSignal<Option<TermScrollFn>>,
    /// Active terminal grid size `(cols, rows)`, for touch-to-cell mapping.
    pub dims: RwSignal<Option<TermDimsFn>>,
    /// Tracks the server mode frame: unknown, multiplexer attach, or plain shell.
    ///
    /// Closing a plain shell requires confirmation because it terminates the process.
    pub attach_mode: RwSignal<Option<bool>>,
    /// Reads the renderer's current mouse mode before touch input emits SGR reports.
    pub mouse_tracking: RwSignal<Option<TermMouseFn>>,
    /// Selects the inclusive xterm range between two visible cells.
    pub select: RwSignal<Option<TermSelectFn>>,
    /// Reads xterm's current selection without normalizing its text.
    pub selection_text: RwSignal<Option<TermSelectionTextFn>>,
    /// Clears xterm's current selection.
    pub clear_selection: RwSignal<Option<TermClearSelectionFn>>,
}

#[component]
pub fn App() -> impl IntoView {
    provide_toasts();
    provide_theme();
    provide_terminal_settings();
    crate::tab_profiles::provide_tab_profiles();
    let route = RwSignal::new(initial_route());
    provide_context(Nav(route));
    provide_context(SettingsReturn(RwSignal::new(Route::TermPicker)));
    provide_context(OpenTerms(RwSignal::new(Vec::<String>::new())));
    provide_context(TermLabels(RwSignal::new(HashMap::new())));
    provide_context(FilesCwd::new());
    provide_context(TermInput {
        send: RwSignal::new(None),
        scroll: RwSignal::new(None),
        focus: RwSignal::new(None),
        armed: RwSignal::new(None),
        scroll_wheel: RwSignal::new(None),
        dims: RwSignal::new(None),
        attach_mode: RwSignal::new(None),
        mouse_tracking: RwSignal::new(None),
        select: RwSignal::new(None),
        selection_text: RwSignal::new(None),
        clear_selection: RwSignal::new(None),
    });
    provide_context(PaletteOpen(RwSignal::new(false)));
    install_keyboard_offset();

    view! {
        <div id="app">
            {move || match route.get() {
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

/// Opens `?term=<name>` directly; otherwise starts at the terminal picker.
fn initial_route() -> Route {
    web_sys::window()
        .and_then(|w| w.location().search().ok())
        .and_then(|s| web_sys::UrlSearchParams::new_with_str(&s).ok())
        .and_then(|p| p.get("term"))
        .filter(|n| !n.is_empty())
        .map_or(Route::TermPicker, |name| Route::Term { name, cwd: None })
}

/// Publishes the `VisualViewport` keyboard height as `--kb` for fixed controls.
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
    update.forget(); // The listener lives for the application lifetime.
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

/// Renders primary navigation outside terminal views.
#[component]
fn TabBar() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;

    let term_active =
        Signal::derive(move || matches!(nav.get(), Route::TermPicker | Route::Term { .. }));
    let files_active = Signal::derive(move || matches!(nav.get(), Route::Files));

    view! {
        <nav class="tabbar fixed bottom-0 left-0 right-0 z-10 flex bg-surface border-t border-line pb-[env(safe-area-inset-bottom,0px)]">
            <TabBarButton
                label="Terminal"
                active=term_active
                on_click=Callback::new(move |()| nav.set(Route::TermPicker))
            />
            <TabBarButton
                label="Files"
                active=files_active
                on_click=Callback::new(move |()| nav.set(Route::Files))
            />
        </nav>
    }
}
