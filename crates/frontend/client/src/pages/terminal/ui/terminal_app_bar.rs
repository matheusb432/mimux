//! Terminal app-bar controls and gestures.

use std::{cell::Cell, rc::Rc};

use leptos::{html, prelude::*};
use leptos_use::{on_click_outside, use_event_listener};
use models::SessionName;
use wasm_bindgen::JsCast;

use super::{
    super::{
        CommandPaletteVisibility, OpenTerminalSessions, TerminalNavigation, TerminalTarget,
        terminal_model::step_session,
    },
    TerminalSelectionInteraction,
};
use crate::shared::ui::{AppBar, LucideIcon};

/// Renders terminal navigation and the non-scrolling swipe surface.
#[component]
pub(in crate::pages::terminal) fn TerminalAppBar(
    active: SessionName,
    selection_interaction: TerminalSelectionInteraction,
) -> impl IntoView {
    let navigation = use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let app_bar = NodeRef::<html::Div>::new();
    let title = active.to_string();
    use_terminal_app_bar_gestures(app_bar, active);
    let selecting = selection_interaction.clone();

    view! {
        <AppBar
            title=title
            back_label="Terminal sessions"
            on_back=Callback::new(move |()| navigation.open_picker())
            node_ref=app_bar
        >
            {move || {
                if selecting.is_selecting() {
                    view! {
                        <TerminalSelectionActions selection_interaction=selection_interaction
                            .clone() />
                    }
                        .into_any()
                } else {
                    view! {
                        <TerminalActions selection_interaction=selection_interaction.clone() />
                    }
                        .into_any()
                }
            }}
        </AppBar>
    }
}

#[component]
fn TerminalSelectionActions(selection_interaction: TerminalSelectionInteraction) -> impl IntoView {
    let pending_interaction = selection_interaction.clone();
    let copy_interaction = selection_interaction.clone();
    view! {
        <div class="ml-auto flex flex-none items-center gap-1 rounded-[12px] border border-line bg-bg p-0.5">
            <button
                type="button"
                class="term-copy-selection flex min-h-10 items-center gap-1.5 rounded-[9px] border border-accent/40 bg-accent/10 px-2.5 text-[11px] font-semibold text-accent cursor-pointer active:scale-[0.98] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-default disabled:opacity-50"
                aria-label="Copy selection"
                disabled=move || pending_interaction.is_copy_pending()
                on:click=move |_| copy_interaction.copy_selection()
            >
                <LucideIcon icon=icondata::LuCopy size=17 />
                "Copy"
            </button>
            <button
                type="button"
                class="term-cancel-selection flex min-h-10 items-center gap-1.5 rounded-[9px] border border-transparent bg-transparent px-2.5 text-[11px] font-semibold text-dim cursor-pointer active:scale-[0.98] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                aria-label="Cancel selection"
                on:click=move |_| selection_interaction.cancel_selection()
            >
                <LucideIcon icon=icondata::LuX size=17 />
                "Cancel"
            </button>
        </div>
    }
}

#[component]
fn TerminalActions(selection_interaction: TerminalSelectionInteraction) -> impl IntoView {
    let palette_open = use_context::<CommandPaletteVisibility>()
        .expect("CommandPaletteVisibility")
        .0;
    let actions_menu = NodeRef::<html::Div>::new();
    let actions_menu_open = RwSignal::new(false);
    let _ = on_click_outside(actions_menu, move |_| actions_menu_open.set(false));
    let selection_readiness = selection_interaction.clone();

    view! {
        <div
            node_ref=actions_menu
            class="relative ml-auto flex flex-none items-center"
            on:keydown=move |event| {
                if event.key() == "Escape" {
                    actions_menu_open.set(false);
                }
            }
        >
            <button
                type="button"
                class="grid h-11 w-11 place-items-center rounded-[11px] border border-line bg-surface text-accent cursor-pointer active:scale-[0.96] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                aria-label="Terminal actions"
                aria-controls="terminal-actions-menu"
                aria-expanded=move || actions_menu_open.get().to_string()
                on:click=move |_| actions_menu_open.update(|open| *open = !*open)
            >
                <LucideIcon icon=icondata::LuSlidersHorizontal size=20 />
            </button>
            {move || {
                let selection_readiness = selection_readiness.clone();
                let selection_interaction = selection_interaction.clone();
                actions_menu_open
                    .get()
                    .then(move || {
                        view! {
                            <div
                                id="terminal-actions-menu"
                                class="bubbly-menu absolute right-0 top-[calc(100%+7px)] z-20 min-w-48 origin-top-right overflow-hidden rounded-[12px] border border-line bg-surface p-1 shadow-[0_14px_34px_rgba(0,0,0,0.38)]"
                            >
                                <button
                                    type="button"
                                    class="flex min-h-11 w-full items-center gap-2.5 rounded-[9px] border-0 bg-transparent px-3 text-left text-[12px] font-semibold text-text cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
                                    aria-label="Command palette"
                                    on:click=move |_| {
                                        actions_menu_open.set(false);
                                        palette_open.set(true);
                                    }
                                >
                                    <LucideIcon icon=icondata::LuCommand size=18 />
                                    "Command palette"
                                </button>
                                <button
                                    type="button"
                                    class="term-select flex min-h-11 w-full items-center gap-2.5 rounded-[9px] border-0 bg-transparent px-3 text-left text-[12px] font-semibold text-text cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-default disabled:opacity-50"
                                    aria-label="Select text"
                                    disabled=move || !selection_readiness.can_begin_selection()
                                    on:click=move |_| {
                                        if selection_interaction.begin_selection() {
                                            actions_menu_open.set(false);
                                        }
                                    }
                                >
                                    <LucideIcon icon=icondata::LuMousePointer2 size=18 />
                                    "Select text"
                                </button>
                            </div>
                        }
                    })
            }}
        </div>
    }
}

fn use_terminal_app_bar_gestures(app_bar: NodeRef<html::Div>, active: SessionName) {
    let navigation = use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let open_terminals = use_context::<OpenTerminalSessions>()
        .expect("OpenTerminalSessions")
        .0;
    let touch_start = Rc::new(Cell::new((0.0_f64, 0.0_f64)));

    {
        let touch_start = Rc::clone(&touch_start);
        let _ = use_event_listener(
            app_bar,
            leptos::ev::touchstart,
            move |event: web_sys::TouchEvent| {
                if let Some(touch) = event.touches().get(0) {
                    touch_start.set((f64::from(touch.client_x()), f64::from(touch.client_y())));
                }
            },
        );
    }

    let _ = use_event_listener(
        app_bar,
        leptos::ev::touchend,
        move |event: web_sys::TouchEvent| {
            let Some(touch) = event.changed_touches().get(0) else {
                return;
            };
            let (start_x, start_y) = touch_start.get();
            let delta_x = f64::from(touch.client_x()) - start_x;
            let delta_y = f64::from(touch.client_y()) - start_y;
            if delta_x.abs() < 40.0 && delta_y.abs() < 40.0 {
                return;
            }
            if delta_x.abs() >= delta_y.abs() {
                if let Some(next) =
                    step_session(&open_terminals.get_untracked(), &active, delta_x < 0.0)
                {
                    navigation.open_terminal(TerminalTarget {
                        name: next,
                        cwd: None,
                    });
                }
            } else if delta_y > 0.0
                && let Some(document) = web_sys::window().and_then(|window| window.document())
                && let Some(active_element) = document.active_element()
            {
                let _ = active_element
                    .unchecked_into::<web_sys::HtmlElement>()
                    .blur();
            }
        },
    );
}
