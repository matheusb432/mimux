//! Browser lifecycle and input handling for one mounted terminal renderer.

mod terminal_backspace_repeat;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use leptos_use::{UseEventListenerOptions, use_event_listener_with_options};
use mimux_i18n::use_i18n;
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;
use send_wrapper::SendWrapper;
use terminal_backspace_repeat::use_terminal_backspace_repeat;

use super::{
    terminal_model::{
        terminal_pointer_input::{CellRect, point_to_cell},
        terminal_selection::TerminalGridCell,
        terminal_swipe::{TerminalSwipeGesture, TerminalSwipeTouch},
        terminal_tabs::step_session,
    },
    terminal_runtime::{
        terminal_renderer::terminal_renderer_contract::{
            TerminalRendererConfig, TerminalRendererTheme,
        },
        terminal_session_runtime::{
            TerminalRuntimeRegistration, await_terminal_font, mount_terminal_session,
        },
    },
    terminal_session_state::TerminalSessionState,
    terminal_state::{SessionGeneration, TerminalSessionsContext},
    ui::terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::terminal_settings::{
        terminal_settings_storage::TerminalSettingsContext, terminal_theme_palette::colors_for,
    },
    shared::toast::toast_context::ToastContext,
};

type TerminalRendererTeardown = Box<dyn FnOnce()>;

#[derive(Clone)]
struct TerminalRendererMountLifecycle {
    alive: Rc<Cell<bool>>,
    teardown: Rc<RefCell<Option<TerminalRendererTeardown>>>,
}

impl TerminalRendererMountLifecycle {
    fn new() -> Self {
        Self {
            alive: Rc::new(Cell::new(true)),
            teardown: Rc::new(RefCell::new(None)),
        }
    }

    fn is_alive(&self) -> bool {
        self.alive.get()
    }

    fn install(&self, teardown: TerminalRendererTeardown) {
        if !self.is_alive() {
            teardown();
            return;
        }
        let previous = self.teardown.borrow_mut().replace(teardown);
        assert!(
            previous.is_none(),
            "terminal renderer teardown installed twice"
        );
    }

    fn dispose(&self) {
        if !self.alive.replace(false) {
            return;
        }
        if let Some(teardown) = self.teardown.borrow_mut().take() {
            teardown();
        }
    }
}

/// Mounts one xterm renderer and owns its browser events and teardown.
#[component]
pub(in crate::views::terminal) fn TerminalSessionRendererHost(
    session_name: SessionName,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    on_missing: Callback<SessionName>,
) -> impl IntoView {
    let terminal_host = NodeRef::<leptos::html::Div>::new();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    use_terminal_backspace_repeat(generation);
    use_terminal_swipe_navigation(terminal_host);
    synchronize_terminal_session_mount(
        terminal_host,
        session_name,
        generation,
        on_ended,
        on_missing,
    );

    let block_mouse_input = |event: web_sys::MouseEvent| {
        event.prevent_default();
        event.stop_propagation();
    };
    let capture = UseEventListenerOptions::default().capture(true);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::mousedown,
        block_mouse_input,
        capture,
    );
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::contextmenu,
        block_mouse_input,
        capture,
    );
    let handle_pointer_down = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            let Some(host) = terminal_host.get_untracked() else {
                return;
            };
            selection_interaction.pointer_down(&host, &event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_sessions_ctx)
            });
        }
    };
    let handle_pointer_move = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            selection_interaction.pointer_move(&event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_sessions_ctx)
            });
        }
    };
    let handle_pointer_up = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            selection_interaction.pointer_up(&event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_sessions_ctx)
            });
        }
    };
    let handle_pointer_cancel = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| selection_interaction.pointer_cancel(&event)
    };
    let handle_pointer_capture_lost = move |event: web_sys::PointerEvent| {
        selection_interaction.pointer_capture_lost(&event);
    };

    view! {
        <div
            node_ref=terminal_host
            data-testid=test_ids::TERMINAL_HOST.value()
            data-terminal-active=move || {
                terminal_sessions_ctx.is_generation_active(generation).to_string()
            }
            class="order-2 flex-1 min-h-0 overflow-hidden touch-none"
            on:focusin=move |_| terminal_sessions_ctx.set_input_focused_for(generation, true)
            on:focusout=move |_| terminal_sessions_ctx.set_input_focused_for(generation, false)
            on:pointerdown=handle_pointer_down
            on:pointermove=handle_pointer_move
            on:pointerup=handle_pointer_up
            on:pointercancel=handle_pointer_cancel
            on:lostpointercapture=handle_pointer_capture_lost
        ></div>
    }
}

fn use_terminal_swipe_navigation(terminal_host: NodeRef<leptos::html::Div>) {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let app_navigation = use_app_navigation();
    let gesture = Rc::new(RefCell::new(TerminalSwipeGesture::default()));

    {
        let gesture = Rc::clone(&gesture);
        let selection_interaction = selection_interaction.clone();
        let _ = use_event_listener_with_options(
            terminal_host,
            leptos::ev::touchstart,
            move |event: web_sys::TouchEvent| {
                let touch = (!selection_interaction.is_selecting_untracked())
                    .then(|| single_swipe_touch(&event.touches()))
                    .flatten();
                gesture.borrow_mut().begin(touch);
            },
            UseEventListenerOptions::default().passive(true),
        );
    }
    {
        let gesture = Rc::clone(&gesture);
        let selection_interaction = selection_interaction.clone();
        let _ = use_event_listener_with_options(
            terminal_host,
            leptos::ev::touchmove,
            move |event: web_sys::TouchEvent| {
                if selection_interaction.is_selecting_untracked() {
                    gesture.borrow_mut().cancel();
                    return;
                }
                gesture
                    .borrow_mut()
                    .update(single_swipe_touch(&event.touches()));
            },
            UseEventListenerOptions::default().passive(true),
        );
    }
    {
        let gesture = Rc::clone(&gesture);
        let selection_interaction = selection_interaction.clone();
        let _ = use_event_listener_with_options(
            terminal_host,
            leptos::ev::touchend,
            move |event: web_sys::TouchEvent| {
                if selection_interaction.is_selecting_untracked() || event.touches().length() != 0 {
                    gesture.borrow_mut().cancel();
                    return;
                }
                let Some(direction) = gesture
                    .borrow_mut()
                    .finish(single_swipe_touch(&event.changed_touches()))
                else {
                    return;
                };
                let Some(active) = terminal_sessions_ctx.active_terminal.get_untracked() else {
                    return;
                };
                let next = terminal_sessions_ctx
                    .sessions
                    .with_untracked(|sessions| step_session(&sessions.names(), &active, direction));
                let Some(name) = next else {
                    return;
                };
                event.prevent_default();
                app_navigation.terminal.terminal(name);
            },
            UseEventListenerOptions::default().passive(false),
        );
    }
    {
        let gesture = Rc::clone(&gesture);
        let _ = use_event_listener_with_options(
            terminal_host,
            leptos::ev::touchcancel,
            move |_: web_sys::TouchEvent| gesture.borrow_mut().cancel(),
            UseEventListenerOptions::default().passive(true),
        );
    }
}

fn single_swipe_touch(touches: &web_sys::TouchList) -> Option<TerminalSwipeTouch> {
    if touches.length() != 1 {
        return None;
    }
    let touch = touches.get(0)?;
    TerminalSwipeTouch::new(
        touch.identifier(),
        f64::from(touch.client_x()),
        f64::from(touch.client_y()),
    )
}

fn synchronize_terminal_session_mount(
    terminal_host: NodeRef<leptos::html::Div>,
    session_name: SessionName,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    on_missing: Callback<SessionName>,
) {
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let toasts = expect_context::<ToastContext>();
    let i18n = use_i18n();
    let mount_error_message =
        td_string!(i18n.get_locale_untracked(), terminal.renderer_failed).to_owned();

    Effect::new(move |_| {
        let Some(host_element) = terminal_host.get() else {
            return;
        };

        // Settings are captured for this mount; persistent renderers retain them until remount.
        let settings = terminal_settings.settings.get_untracked();
        let theme = TerminalRendererTheme::from_palette(&colors_for(settings.terminal_theme()));
        let configuration = TerminalRendererConfig::new(theme, settings.font_size());
        let session_name = session_name.clone();
        let ended_handler = Rc::new(move || on_ended.run(())) as Rc<dyn Fn()>;
        let missing_handler =
            Rc::new(move |session_name| on_missing.run(session_name)) as Rc<dyn Fn(SessionName)>;
        let registration = TerminalRuntimeRegistration::new(
            terminal_sessions_ctx,
            terminal_session_state,
            generation,
            ended_handler,
            missing_handler,
        );
        let lifecycle = TerminalRendererMountLifecycle::new();
        let mount_error_message = mount_error_message.clone();

        on_cleanup({
            // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
            let lifecycle = SendWrapper::new(lifecycle.clone());
            move || lifecycle.dispose()
        });

        spawn_local(async move {
            await_terminal_font(&configuration).await;
            if !lifecycle.is_alive() {
                return;
            }
            let teardown = match mount_terminal_session(
                &host_element,
                &configuration,
                &session_name,
                registration,
            ) {
                Ok(teardown) => teardown,
                Err(error) => {
                    web_sys::console::error_1(
                        &format!("terminal renderer mount failed: {error:#}").into(),
                    );
                    toasts.error(mount_error_message.clone());
                    return;
                }
            };
            lifecycle.install(teardown);
        });
    });
}

fn visible_pointer_cell(
    event: &web_sys::PointerEvent,
    terminal_host: &NodeRef<leptos::html::Div>,
    terminal_sessions_ctx: TerminalSessionsContext,
) -> TerminalGridCell {
    let (columns, rows) = current_dimensions(terminal_sessions_ctx);
    let (column, row) = point_to_cell(
        f64::from(event.client_x()),
        f64::from(event.client_y()),
        xterm_screen_rect(terminal_host),
        columns,
        rows,
    );
    TerminalGridCell {
        column: u32::from(column),
        row: u32::from(row),
    }
}

/// Returns the mounted xterm grid rectangle or a zero rectangle before mount.
fn xterm_screen_rect(terminal_host: &NodeRef<leptos::html::Div>) -> CellRect {
    let Some(host) = terminal_host.get_untracked() else {
        return zero_rect();
    };
    let Ok(Some(screen)) = host.query_selector(".xterm-screen") else {
        return zero_rect();
    };
    element_rect(&screen)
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
fn current_dimensions(terminal_sessions_ctx: TerminalSessionsContext) -> (u16, u16) {
    terminal_sessions_ctx
        .map_active_capabilities_untracked(|capabilities| (capabilities.dimensions)())
        .unwrap_or((1, 1))
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::TerminalRendererMountLifecycle;

    #[test]
    fn dispose_executes_teardown_once() {
        let lifecycle = TerminalRendererMountLifecycle::new();
        let teardown_count = Rc::new(Cell::new(0));
        let teardown_count_for_callback = Rc::clone(&teardown_count);
        lifecycle.install(Box::new(move || {
            teardown_count_for_callback.set(teardown_count_for_callback.get() + 1);
        }));

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);
    }

    #[test]
    fn install_after_dispose_executes_teardown_once() {
        let lifecycle = TerminalRendererMountLifecycle::new();
        lifecycle.dispose();

        let teardown_count = Rc::new(Cell::new(0));
        let teardown_count_for_callback = Rc::clone(&teardown_count);
        lifecycle.install(Box::new(move || {
            teardown_count_for_callback.set(teardown_count_for_callback.get() + 1);
        }));
        assert_eq!(teardown_count.get(), 1);

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);
    }
}
