use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{portal::Portal, prelude::*, task::spawn_local};
use leptos_use::{UseTimeoutFnReturn, use_timeout_fn};
use send_wrapper::SendWrapper;

use super::{
    clipboard,
    gestures::use_session_swipe,
    render::{self, TermTheme, TerminalConfig},
    runtime::{TeardownHolder, await_terminal_font, mount_terminal},
    selection::VisibleCell,
    tabs,
};
use crate::{
    app::{Nav, OpenTerms, Route, SettingsReturn, TermInput, TermLabels, open_settings},
    input::{
        keybar::PaletteOpen,
        mouse::{CellRect, Gesture, MouseButton, classify, sgr_mouse, touch_to_cell},
    },
    shared::ui::{
        AppBar, DialogActionButton, DialogActions, DialogCard, DialogIntro, EmptyState, Eyebrow,
        HeaderIconButton, NavRow, ScreenBody,
    },
    tab_profiles::TabProfilesCtx,
    terminal_settings::TerminalSettingsCtx,
    toasts::ToastsCtx,
};

const COPY_ATTEMPT_WINDOW_MS: f64 = 5_000.0;

/// Lists profile and ad-hoc tabs and offers a new home-directory shell.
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
    // Display home until the server reports the shell's first working directory.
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

/// Generates an ad-hoc shell identity from platform random bits.
fn new_shell_name() -> String {
    tabs::AdHocShellId::from_bits(js_sys::Math::random().to_bits()).into_name()
}

/// Returns the active profile's tab identities.
fn active_profile_tab_names(config: Option<models::TabProfiles>) -> Option<Vec<String>> {
    let cfg = config?;
    let active = cfg.active()?;
    cfg.profile(active.as_str()).map(|profile| {
        profile
            .tabs()
            .iter()
            .map(|tab| tab.as_ref().to_string())
            .collect()
    })
}

/// Renders terminal navigation and the non-scrolling swipe surface.
#[component]
fn TermAppBar(
    active: String,
    selection_mode: RwSignal<bool>,
    copy_pending: RwSignal<bool>,
    on_copy: UnsyncCallback<()>,
    on_cancel: UnsyncCallback<()>,
) -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let palette = use_context::<PaletteOpen>().expect("PaletteOpen ctx").0;
    let ti = use_context::<TermInput>().expect("TermInput ctx");
    let bar = NodeRef::<leptos::html::Div>::new();
    use_session_swipe(bar, active.clone());

    view! {
        <AppBar
            title=active.clone()
            back_label="Terminal sessions"
            on_back=Callback::new(move |()| nav.set(Route::TermPicker))
            node_ref=bar
        >
            {move || {
                if selection_mode.get() {
                    view! {
                        <div class="ml-auto flex flex-none items-center gap-1">
                            <button
                                type="button"
                                class="term-copy-selection min-h-8 rounded-[8px] border border-accent/40 bg-accent/10 px-2.5 text-[11px] font-semibold text-accent cursor-pointer active:scale-[0.98] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-default disabled:opacity-50"
                                aria-label="Copy selection"
                                disabled=move || copy_pending.get()
                                on:click=move |_| on_copy.run(())
                            >
                                "Copy"
                            </button>
                            <button
                                type="button"
                                class="term-cancel-selection min-h-8 rounded-[8px] border border-line bg-transparent px-2.5 text-[11px] font-semibold text-dim cursor-pointer active:scale-[0.98] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                aria-label="Cancel selection"
                                on:click=move |_| on_cancel.run(())
                            >
                                "Cancel"
                            </button>
                        </div>
                    }
                        .into_any()
                } else {
                    view! {
                        <div class="ml-auto flex flex-none items-center gap-1">
                            <button
                                type="button"
                                class="grid min-h-8 min-w-8 place-items-center border-0 bg-transparent text-base font-light leading-none text-accent cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                aria-label="Command palette"
                                on:click=move |_| palette.set(true)
                            >
                                "\u{2318}"
                            </button>
                            <button
                                type="button"
                                class="term-select min-h-8 rounded-[8px] border border-line bg-transparent px-2.5 text-[11px] font-semibold text-dim cursor-pointer active:scale-[0.98] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-default disabled:opacity-50"
                                aria-label="Select text"
                                disabled=move || !selection_controls_ready(ti)
                                on:click=move |_| {
                                    if !selection_controls_ready(ti) {
                                        return;
                                    }
                                    if let Some(clear) = ti.clear_selection.get_untracked() {
                                        (clear)();
                                    }
                                    selection_mode.set(true);
                                }
                            >
                                "Select"
                            </button>
                        </div>
                    }
                        .into_any()
                }
            }}
        </AppBar>
    }
}

/// Mounts one terminal renderer and bridges it to a WebSocket PTY stream.
///
/// Binary frames carry PTY bytes; shared control frames carry mode, directory, heartbeat, and
/// resize state.
#[component]
#[expect(
    clippy::too_many_lines,
    reason = "Leptos terminal screen owns the tab registration and view chrome boundary"
)]
pub fn TerminalView(name: String, cwd: Option<String>) -> impl IntoView {
    let node: NodeRef<leptos::html::Div> = NodeRef::new();
    let terminal_settings = use_context::<TerminalSettingsCtx>().expect("TerminalSettingsCtx");
    let ti = use_context::<TermInput>().expect("TermInput ctx");
    let toasts = use_context::<ToastsCtx>().expect("ToastsCtx");
    let selection_mode = RwSignal::new(false);
    let drag_start = Rc::new(Cell::new(None::<VisibleCell>));
    let active_pointer = Rc::new(Cell::new(None::<i32>));
    let copy_pending = RwSignal::new(false);
    let clipboard = clipboard::use_clipboard();
    let pending_for_timeout = copy_pending;
    let UseTimeoutFnReturn {
        start: start_copy_timeout,
        stop: stop_copy_timeout,
        ..
    } = use_timeout_fn(
        move |()| pending_for_timeout.set(false),
        COPY_ATTEMPT_WINDOW_MS,
    );

    let cancel_selection = {
        let drag_start = Rc::clone(&drag_start);
        let active_pointer = Rc::clone(&active_pointer);
        let stop_copy_timeout = stop_copy_timeout.clone();
        UnsyncCallback::new(move |()| {
            stop_copy_timeout();
            release_active_pointer(&node, active_pointer.get());
            reset_selection_state(
                ti,
                selection_mode,
                &drag_start,
                &active_pointer,
                copy_pending,
            );
        })
    };

    let copy_selection = {
        let start_copy_timeout = start_copy_timeout.clone();
        UnsyncCallback::new(move |()| {
            if copy_pending.get_untracked() {
                return;
            }
            let Some(selection_text) = ti.selection_text.get_untracked() else {
                return;
            };
            let text = (selection_text)();
            if text.is_empty() {
                toasts.warning("Select terminal text first");
                return;
            }
            copy_pending.set(true);
            start_copy_timeout(());
            clipboard.copy.run(text);
        })
    };

    {
        let drag_start = Rc::clone(&drag_start);
        let active_pointer = Rc::clone(&active_pointer);
        let stop_copy_timeout = stop_copy_timeout.clone();
        Effect::new(move |_| {
            if clipboard.copied.get() && copy_pending.get_untracked() {
                stop_copy_timeout();
                release_active_pointer(&node, active_pointer.get());
                reset_selection_state(
                    ti,
                    selection_mode,
                    &drag_start,
                    &active_pointer,
                    copy_pending,
                );
                toasts.success("Terminal selection copied");
            }
        });
    }

    on_cleanup({
        let sw_drag_start = SendWrapper::new(Rc::clone(&drag_start));
        let sw_active_pointer = SendWrapper::new(Rc::clone(&active_pointer));
        let stop_copy_timeout = stop_copy_timeout.clone();
        move || {
            stop_copy_timeout();
            selection_mode.set(false);
            copy_pending.set(false);
            sw_drag_start.set(None);
            sw_active_pointer.set(None);
        }
    });

    // Register from an effect so route rendering never mutates its own tab signal.
    let open_terms = use_context::<OpenTerms>().expect("OpenTerms ctx").0;
    let reg_name = name.clone();
    Effect::new(move |_| {
        let reg_name = reg_name.clone();
        open_terms.update(|t| {
            tabs::open_tab(t, &reg_name);
        });
    });

    let active_name_bar = name.clone();
    let active_name_tabs = name.clone();

    Effect::new(move |_| {
        let Some(el) = node.get() else { return };

        // The renderer theme is fixed for this mount; changing it remounts the terminal route.
        let stored = terminal_settings.settings.get_untracked();
        let font_size = stored.font_size();
        let theme = match render::palette::colors_for(stored.terminal_theme()) {
            Some(p) => TermTheme::from_palette(&p),
            None => TermTheme::from_root_vars(),
        };
        let cfg = TerminalConfig::new(theme, font_size);

        let name = name.clone();
        let cwd = cwd.clone();

        // Register cleanup before awaiting the font so route disposal cannot orphan a late mount.
        let holder: TeardownHolder = Rc::new(RefCell::new(None));
        let alive = Rc::new(Cell::new(true));
        on_cleanup({
            // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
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
                return;
            }
            let teardown = mount_terminal(&el, &cfg, &name, cwd.as_deref(), term_input, labels);
            if alive_fill.get() {
                *holder_fill.borrow_mut() = Some(teardown);
            } else {
                teardown();
            }
        });
    });

    // The terminal host tracks taps only; the separate roller owns touch scrolling.
    let touch_start = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
    let touch_fingers = Rc::new(Cell::new(0usize));

    let on_touchstart = {
        let touch_start = touch_start.clone();
        let touch_fingers = touch_fingers.clone();
        move |ev: web_sys::TouchEvent| {
            if selection_mode.get_untracked() {
                ev.prevent_default();
                return;
            }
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
            if selection_mode.get_untracked() {
                ev.prevent_default();
                return;
            }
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

    let on_pointerdown = {
        let drag_start = Rc::clone(&drag_start);
        let active_pointer = Rc::clone(&active_pointer);
        move |event: web_sys::PointerEvent| {
            if !selection_mode.get_untracked() {
                return;
            }
            event.prevent_default();
            if active_pointer.get().is_some() {
                return;
            }
            let cell = visible_pointer_cell(&event, &node, ti);
            let pointer_id = event.pointer_id();
            drag_start.set(Some(cell));
            active_pointer.set(Some(pointer_id));
            if let Some(select) = ti.select.get_untracked() {
                (select)(cell, cell);
            }
            if let Some(host) = node.get_untracked() {
                let _ = host.set_pointer_capture(pointer_id);
            }
        }
    };

    let on_pointermove = {
        let drag_start = Rc::clone(&drag_start);
        let active_pointer = Rc::clone(&active_pointer);
        move |event: web_sys::PointerEvent| {
            if !selection_mode.get_untracked() || active_pointer.get() != Some(event.pointer_id()) {
                return;
            }
            event.prevent_default();
            if let Some(start) = drag_start.get()
                && let Some(select) = ti.select.get_untracked()
            {
                (select)(start, visible_pointer_cell(&event, &node, ti));
            }
        }
    };

    let on_pointerup = {
        let drag_start = Rc::clone(&drag_start);
        let active_pointer = Rc::clone(&active_pointer);
        move |event: web_sys::PointerEvent| {
            if !selection_mode.get_untracked() || active_pointer.get() != Some(event.pointer_id()) {
                return;
            }
            event.prevent_default();
            if let Some(start) = drag_start.get()
                && let Some(select) = ti.select.get_untracked()
            {
                (select)(start, visible_pointer_cell(&event, &node, ti));
            }
            release_active_pointer(&node, active_pointer.get());
            drag_start.set(None);
            active_pointer.set(None);
        }
    };

    let on_pointercancel = {
        let drag_start = Rc::clone(&drag_start);
        let active_pointer = Rc::clone(&active_pointer);
        move |event: web_sys::PointerEvent| {
            if !selection_mode.get_untracked() || active_pointer.get() != Some(event.pointer_id()) {
                return;
            }
            event.prevent_default();
            release_active_pointer(&node, active_pointer.get());
            drag_start.set(None);
            active_pointer.set(None);
        }
    };

    view! {
        <div class="screen terminal-screen">
            <TermAppBar
                active=active_name_bar
                selection_mode=selection_mode
                copy_pending=copy_pending
                on_copy=copy_selection
                on_cancel=cancel_selection
            />
            <div
                node_ref=node
                class="termhost flex-1 min-h-0 overflow-hidden touch-none"
                on:touchstart=on_touchstart
                on:touchend=on_touchend
                on:pointerdown=on_pointerdown
                on:pointermove=on_pointermove
                on:pointerup=on_pointerup
                on:pointercancel=on_pointercancel
                on:contextmenu=move |event| {
                    if selection_mode.get_untracked() {
                        event.prevent_default();
                    }
                }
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

fn selection_controls_ready(ti: TermInput) -> bool {
    ti.select.with(Option::is_some)
        && ti.selection_text.with(Option::is_some)
        && ti.clear_selection.with(Option::is_some)
}

fn reset_selection_state(
    ti: TermInput,
    selection_mode: RwSignal<bool>,
    drag_start: &Cell<Option<VisibleCell>>,
    active_pointer: &Cell<Option<i32>>,
    copy_pending: RwSignal<bool>,
) {
    if let Some(clear) = ti.clear_selection.get_untracked() {
        (clear)();
    }
    drag_start.set(None);
    active_pointer.set(None);
    copy_pending.set(false);
    selection_mode.set(false);
}

fn visible_pointer_cell(
    event: &web_sys::PointerEvent,
    node: &NodeRef<leptos::html::Div>,
    ti: TermInput,
) -> VisibleCell {
    let (columns, rows) = current_dims(ti);
    let (column, row) = touch_to_cell(
        f64::from(event.client_x()),
        f64::from(event.client_y()),
        xterm_screen_rect(node),
        columns,
        rows,
    );
    VisibleCell {
        column: u32::from(column),
        row: u32::from(row),
    }
}

fn release_active_pointer(node: &NodeRef<leptos::html::Div>, pointer_id: Option<i32>) {
    let (Some(host), Some(pointer_id)) = (node.get_untracked(), pointer_id) else {
        return;
    };
    if host.has_pointer_capture(pointer_id) {
        let _ = host.release_pointer_capture(pointer_id);
    }
}

/// Returns the mounted xterm grid rectangle or a zero rectangle before mount.
fn xterm_screen_rect(node: &NodeRef<leptos::html::Div>) -> CellRect {
    let Some(host) = node.get_untracked() else {
        return zero_rect();
    };
    let Ok(Some(screen)) = host.query_selector(".xterm-screen") else {
        return zero_rect();
    };
    element_rect(&screen)
}

/// Returns the mounted host rectangle or a zero rectangle before mount.
fn host_rect(node: &NodeRef<leptos::html::Div>) -> CellRect {
    node.get_untracked()
        .map_or_else(zero_rect, |element| element_rect(&element))
}

fn element_rect(element: &web_sys::Element) -> CellRect {
    let rect = element.get_bounding_client_rect();
    CellRect {
        left: rect.left(),
        top: rect.top(),
        width: rect.width(),
        height: rect.height(),
    }
}

const fn zero_rect() -> CellRect {
    CellRect {
        left: 0.0,
        top: 0.0,
        width: 0.0,
        height: 0.0,
    }
}

/// Returns the active grid size or `(1, 1)` before mount.
fn current_dims(ti: TermInput) -> (u16, u16) {
    ti.dims.get_untracked().map_or((1, 1), |f| (f)())
}

/// Renders profile-ordered terminal tabs and their close controls.
///
/// Only the active tab owns a PTY. Closing its plain shell requires confirmation; attachments and
/// inactive tabs close immediately.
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
                    // Defer mutation until the handler unwinds; synchronous navigation disposes this reactive scope reentrantly.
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
                                // The mode frame arrives after render, so the active tab's close policy stays reactive.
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
                                                <TabCloseButton
                                                    aria_label="Close terminal tab"
                                                    on_click=Callback::new(move |()| {
                                                        do_close(to_close.clone());
                                                    })
                                                />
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
            <TabCloseButton
                aria_label="Close terminal tab"
                danger=true
                on_click=Callback::new(move |()| confirming.set(true))
            />
            {move || {
                if confirming.get() {
                    let name = name.clone();
                    // Portal to <body>: the tab strip is a composited touch scroller whose WebKit
                    // stacking context pins descendant fixed overlays under the terminal layers.
                    view! {
                        <Portal>
                            <div class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20"></div>
                            <div class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                                {
                                    let name = name.clone();
                                    view! {
                                        <DialogCard role="dialog" aria_modal=true>
                                            <DialogIntro
                                                title="Close shell?"
                                                description="Closing this tab ends the shell — anything running in it stops."
                                            />
                                            <DialogActions>
                                                <button
                                                    class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text"
                                                    on:click=move |_| confirming.set(false)
                                                >
                                                    "Cancel"
                                                </button>
                                                <DialogActionButton
                                                    danger=true
                                                    on_click=Callback::new(move |()| {
                                                        on_confirm.run(name.clone());
                                                    })
                                                >
                                                    "Close"
                                                </DialogActionButton>
                                            </DialogActions>
                                        </DialogCard>
                                    }
                                }
                            </div>
                        </Portal>
                    }
                        .into_any()
                } else {
                    ().into_any()
                }
            }}
        </>
    }
}

/// Renders a tab-strip close control. `danger` hovers red for controls that trigger a
/// confirmation, versus a neutral hover for an immediate close.
#[component]
fn TabCloseButton(
    #[prop(into)] aria_label: String,
    #[prop(optional)] danger: bool,
    on_click: Callback<()>,
) -> impl IntoView {
    let class = if danger {
        "bg-transparent border-0 text-faint cursor-pointer text-[15px] leading-none py-2 px-3 hover:text-danger"
    } else {
        "bg-transparent border-0 text-faint cursor-pointer text-[15px] leading-none py-2 px-3 hover:text-text"
    };

    view! {
        <button class=class aria-label=aria_label on:click=move |_| on_click.run(())>
            "×"
        </button>
    }
}
