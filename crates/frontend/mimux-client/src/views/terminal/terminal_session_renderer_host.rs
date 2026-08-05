//! Browser lifecycle and input handling for one mounted terminal renderer.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{prelude::*, task::spawn_local};
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;
use send_wrapper::SendWrapper;

use super::{
    TerminalSessionLabels, TerminalSessionState,
    terminal_model::{
        CellRect, Gesture, MouseButton, TerminalGridCell, classify, sgr_mouse, touch_to_cell,
    },
    terminal_runtime::{
        TerminalRendererConfig, TerminalRendererTheme, await_terminal_font, mount_terminal_session,
    },
    ui::TerminalSelectionInteraction,
};
use crate::{
    entities::terminal_settings::{TerminalSettingsContext, colors_for},
    shared::toast::ToastContext,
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

#[derive(Default)]
struct TerminalTouchSequence {
    start: Cell<(f64, f64)>,
    finger_count: Cell<usize>,
}

impl TerminalTouchSequence {
    fn begin(&self, event: &web_sys::TouchEvent) -> usize {
        let finger_count = event.touches().length() as usize;
        self.finger_count.set(finger_count);
        if let Some(touch) = event.touches().get(0) {
            self.start
                .set((f64::from(touch.client_x()), f64::from(touch.client_y())));
        }
        finger_count
    }

    fn finish(&self, event: &web_sys::TouchEvent) -> Option<Gesture> {
        let touch = event.changed_touches().get(0)?;
        let end = (f64::from(touch.client_x()), f64::from(touch.client_y()));
        Some(classify(
            self.finger_count.get(),
            self.start.get(),
            end,
            10.0,
        ))
    }
}

/// Mounts one xterm renderer and owns its browser events and teardown.
#[component]
pub(in crate::views::terminal) fn TerminalSessionRendererHost(
    session_name: SessionName,
    working_directory: Option<String>,
    selection_interaction: TerminalSelectionInteraction,
) -> impl IntoView {
    let terminal_host = NodeRef::<leptos::html::Div>::new();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    synchronize_terminal_session_mount(
        terminal_host,
        session_name,
        working_directory,
        terminal_session_state,
    );

    let touch_sequence = Rc::new(TerminalTouchSequence::default());
    let handle_touch_start =
        terminal_touch_start_handler(Rc::clone(&touch_sequence), selection_interaction.clone());
    let handle_touch_end = terminal_touch_end_handler(
        touch_sequence,
        selection_interaction.clone(),
        terminal_host,
        terminal_session_state,
    );
    let handle_pointer_down = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            let Some(host) = terminal_host.get_untracked() else {
                return;
            };
            selection_interaction.pointer_down(&host, &event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_session_state)
            });
        }
    };
    let handle_pointer_move = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            selection_interaction.pointer_move(&event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_session_state)
            });
        }
    };
    let handle_pointer_up = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| {
            selection_interaction.pointer_up(&event, || {
                visible_pointer_cell(&event, &terminal_host, terminal_session_state)
            });
        }
    };
    let handle_pointer_cancel = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| selection_interaction.pointer_cancel(&event)
    };
    let handle_pointer_capture_lost = {
        let selection_interaction = selection_interaction.clone();
        move |event: web_sys::PointerEvent| selection_interaction.pointer_capture_lost(&event)
    };

    view! {
        <div
            node_ref=terminal_host
            data-testid=test_ids::TERMINAL_HOST.value()
            class="order-2 flex-1 min-h-0 overflow-hidden touch-none"
            on:touchstart=handle_touch_start
            on:touchend=handle_touch_end
            on:pointerdown=handle_pointer_down
            on:pointermove=handle_pointer_move
            on:pointerup=handle_pointer_up
            on:pointercancel=handle_pointer_cancel
            on:lostpointercapture=handle_pointer_capture_lost
            on:contextmenu=move |event| {
                if selection_interaction.is_selecting_untracked() {
                    event.prevent_default();
                }
            }
        ></div>
    }
}

fn terminal_touch_start_handler(
    touch_sequence: Rc<TerminalTouchSequence>,
    selection_interaction: TerminalSelectionInteraction,
) -> impl Fn(web_sys::TouchEvent) {
    move |event| {
        if selection_interaction.is_selecting_untracked() {
            event.prevent_default();
            return;
        }
        if touch_sequence.begin(&event) >= 2 {
            event.prevent_default();
        }
    }
}

fn terminal_touch_end_handler(
    touch_sequence: Rc<TerminalTouchSequence>,
    selection_interaction: TerminalSelectionInteraction,
    terminal_host: NodeRef<leptos::html::Div>,
    terminal_session_state: TerminalSessionState,
) -> impl Fn(web_sys::TouchEvent) {
    move |event| {
        if selection_interaction.is_selecting_untracked() {
            event.prevent_default();
            return;
        }
        let Some(Gesture::Tap { x, y }) = touch_sequence.finish(&event) else {
            return;
        };
        terminal_session_state
            .mounted_capabilities
            .with_untracked(|mounted| {
                let Some(capabilities) = mounted.as_ref() else {
                    return;
                };
                let (columns, rows) = (capabilities.dimensions)();
                let (column, row) =
                    touch_to_cell(x, y, terminal_host_rect(&terminal_host), columns, rows);
                if (capabilities.mouse_tracking)().reports_enabled() {
                    (capabilities.send)(&sgr_mouse(MouseButton::Left, column, row, true));
                    (capabilities.send)(&sgr_mouse(MouseButton::Left, column, row, false));
                }
                (capabilities.focus)();
            });
    }
}

fn synchronize_terminal_session_mount(
    terminal_host: NodeRef<leptos::html::Div>,
    session_name: SessionName,
    working_directory: Option<String>,
    terminal_session_state: TerminalSessionState,
) {
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let terminal_labels = expect_context::<TerminalSessionLabels>().0;
    let toasts = expect_context::<ToastContext>();

    Effect::new(move |_| {
        let Some(host_element) = terminal_host.get() else {
            return;
        };

        // The renderer theme is fixed for this mount; changing it remounts the terminal route.
        let settings = terminal_settings.settings.get_untracked();
        let theme = TerminalRendererTheme::from_palette(&colors_for(settings.terminal_theme()));
        let configuration = TerminalRendererConfig::new(theme, settings.font_size());
        let session_name = session_name.clone();
        let working_directory = working_directory.clone();
        let lifecycle = TerminalRendererMountLifecycle::new();

        on_cleanup({
            // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
            let lifecycle = SendWrapper::new(lifecycle.clone());
            move || lifecycle.dispose()
        });

        spawn_local(async move {
            await_terminal_font().await;
            if !lifecycle.is_alive() {
                return;
            }
            let teardown = match mount_terminal_session(
                &host_element,
                &configuration,
                &session_name,
                working_directory.as_deref(),
                terminal_session_state,
                terminal_labels,
            ) {
                Ok(teardown) => teardown,
                Err(error) => {
                    toasts.error(error.to_string());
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
    terminal_session_state: TerminalSessionState,
) -> TerminalGridCell {
    let (columns, rows) = current_dimensions(terminal_session_state);
    let (column, row) = touch_to_cell(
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

/// Returns the mounted host rectangle or a zero rectangle before mount.
fn terminal_host_rect(terminal_host: &NodeRef<leptos::html::Div>) -> CellRect {
    terminal_host
        .get_untracked()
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
fn current_dimensions(terminal_session_state: TerminalSessionState) -> (u16, u16) {
    terminal_session_state
        .mounted_capabilities
        .with_untracked(|mounted| {
            mounted
                .as_ref()
                .map_or((1, 1), |capabilities| (capabilities.dimensions)())
        })
}
