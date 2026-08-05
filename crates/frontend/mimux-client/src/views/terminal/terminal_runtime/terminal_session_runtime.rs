use std::{cell::Cell, rc::Rc};

use futures_util::future::select;
use gloo_timers::future::TimeoutFuture;
use js_sys::Uint8Array;
use leptos::prelude::*;
use mimux_models::SessionName;
use mimux_wire::terminal::{
    TerminalClientMessage, TerminalServerMessage, decode_terminal_server_message,
};
use send_wrapper::SendWrapper;
use thiserror::Error;
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::MessageEvent;

use super::{
    super::{
        MountedTerminalCapabilities, TerminalSessionState,
        api::terminal_websocket_url,
        terminal_model::{
            MouseTracking, TerminalGridCell, WheelAction, WheelTicks, apply_armed_modifier,
            to_xterm_selection, wheel_action, wheel_report_bytes,
        },
    },
    terminal_connection::{
        TerminalBinarySink, TerminalConnection, TerminalConnectionConfig, TerminalConnectionHandle,
    },
    terminal_renderer::{TerminalRenderer, TerminalRendererConfig, create_terminal_renderer},
};

/// Waits for Maple Mono before xterm measures its cell width.
///
/// Font loading is best-effort so a missing font cannot block terminal mount.
pub(in crate::views::terminal) async fn await_terminal_font() {
    const FONT_LOAD_TIMEOUT_MS: u32 = 5_000;

    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let font_load = wasm_bindgen_futures::JsFuture::from(doc.fonts().load("1em 'Maple Mono'"));
    let timeout = TimeoutFuture::new(FONT_LOAD_TIMEOUT_MS);
    futures_util::pin_mut!(font_load);
    futures_util::pin_mut!(timeout);
    let _ = select(font_load, timeout).await;
}

/// Routes wheel ticks to SGR reporting or local scrollback using the live mouse mode.
fn wheel_sink(renderer: Rc<dyn TerminalRenderer>, send: TerminalBinarySink) -> Rc<dyn Fn(i32)> {
    Rc::new(move |delta: i32| {
        let ticks = WheelTicks(delta);
        match wheel_action(renderer.mouse_tracking(), ticks) {
            WheelAction::Idle => {}
            WheelAction::Scrollback(lines) => renderer.scroll_lines(lines),
            WheelAction::Report(ticks) => send_wheel_reports(renderer.as_ref(), &send, ticks),
        }
    })
}

/// Sends one SGR wheel report per requested tick.
fn send_wheel_reports(
    renderer: &dyn TerminalRenderer,
    send: &TerminalBinarySink,
    ticks: WheelTicks,
) {
    let (columns, rows) = renderer.dims();
    let bytes = wheel_report_bytes(ticks, columns, rows);
    for _ in 0..ticks.magnitude() {
        send(&bytes);
    }
}

fn tracking_sink(renderer: Rc<dyn TerminalRenderer>) -> Rc<dyn Fn() -> MouseTracking> {
    Rc::new(move || renderer.mouse_tracking())
}

#[derive(Debug, Error)]
pub(in crate::views::terminal) enum TerminalMountError {
    #[error("the terminal renderer requires a browser window")]
    MissingWindow,
    #[error("the browser location did not expose its protocol")]
    MissingProtocol,
    #[error("the browser location did not expose its host")]
    MissingHost,
    #[error("the terminal renderer could not observe browser resizes")]
    ResizeListener,
}

/// Mounts the renderer and PTY connection and returns their ordered teardown.
#[expect(
    clippy::too_many_lines,
    reason = "one browser resource lifecycle owns socket, resize, visibility, input, and teardown"
)]
pub(in crate::views::terminal) fn mount_terminal_session(
    host_element: &web_sys::Element,
    configuration: &TerminalRendererConfig,
    session_name: &SessionName,
    working_directory: Option<&str>,
    terminal_session_state: TerminalSessionState,
    terminal_labels: RwSignal<std::collections::HashMap<SessionName, String>>,
) -> Result<Box<dyn FnOnce()>, TerminalMountError> {
    const SETTLE_MS: i32 = 120;

    let resize_window = web_sys::window().ok_or(TerminalMountError::MissingWindow)?;
    let location = resize_window.location();
    let protocol = location
        .protocol()
        .map_err(|_| TerminalMountError::MissingProtocol)?;
    let host = location
        .host()
        .map_err(|_| TerminalMountError::MissingHost)?;
    let url = terminal_websocket_url(&protocol, &host, session_name, working_directory);

    let renderer: Rc<dyn TerminalRenderer> = Rc::from(create_terminal_renderer(configuration));
    renderer.mount(host_element.unchecked_ref::<web_sys::Element>());

    // The byte sink follows socket replacement, so input survives reconnects and iOS resume
    // recovery.
    let attach_mode = terminal_session_state.attach_mode;
    let label_session_name = session_name.clone();

    // Application heartbeats require explicit acknowledgements; WebSocket Pong frames do not count
    // for liveness.
    let frame_renderer = Rc::clone(&renderer);
    let frame_handler = Box::new(
        move |connection: &TerminalConnectionHandle, event: &MessageEvent| {
            let data = event.data();
            let text = match data.dyn_into::<js_sys::ArrayBuffer>() {
                Ok(buffer) => {
                    frame_renderer.write(&Uint8Array::new(&buffer));
                    return;
                }
                Err(data) => data.as_string(),
            };
            let Some(text) = text else { return };
            match decode_terminal_server_message(&text) {
                Some(TerminalServerMessage::Mode { attach }) => {
                    attach_mode.set(Some(attach));
                }
                Some(TerminalServerMessage::Cwd { label }) => {
                    let session_name = label_session_name.clone();
                    terminal_labels.update(|labels| {
                        labels.insert(session_name, label);
                    });
                }
                Some(TerminalServerMessage::Heartbeat) => {
                    connection.send_message(&TerminalClientMessage::HeartbeatAck);
                }
                None => {}
            }
        },
    ) as Box<dyn Fn(&TerminalConnectionHandle, &MessageEvent)>;

    // Reconnect may follow a resize or resolve to a different mode, so clear mode and fit again.
    let open_renderer = Rc::clone(&renderer);
    let open_handler = Box::new(move |connection: &TerminalConnectionHandle| {
        attach_mode.set(None);
        let (columns, rows) = open_renderer.fit();
        connection.send_message(&TerminalClientMessage::Resize {
            cols: columns,
            rows,
        });
    }) as Box<dyn Fn(&TerminalConnectionHandle)>;

    let connection = TerminalConnection::start(TerminalConnectionConfig {
        url: Box::new(move || url.clone()),
        on_frame: frame_handler,
        on_open: open_handler,
        // Terminal reconnects are transparent; this view has no connection-state chrome.
        on_state: Box::new(|_| {}),
    });

    {
        let send_input = connection.binary_sink();
        let armed_modifier = terminal_session_state.armed_modifier;
        renderer.on_input(Box::new(move |bytes| {
            let (output_bytes, next_modifier) =
                apply_armed_modifier(armed_modifier.get_untracked(), &bytes);
            if armed_modifier.get_untracked() != next_modifier {
                armed_modifier.set(next_modifier);
            }
            send_input(&output_bytes);
        }));
    }

    // Keyboard animation emits resize events every frame, while fit performs synchronous layout.
    // Fit once at burst start to keep the cursor visible, then once after the burst to avoid WebKit
    // jank.
    let resize_renderer = Rc::clone(&renderer);
    let resize_connection = connection.clone();
    let fit_now = Rc::new(move || {
        let (columns, rows) = resize_renderer.fit();
        resize_connection.send_message(&TerminalClientMessage::Resize {
            cols: columns,
            rows,
        });
    });
    let in_burst: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let fit_trailing = Rc::clone(&fit_now);
    let in_burst_trailing = Rc::clone(&in_burst);
    let do_fit = Closure::<dyn FnMut()>::new(move || {
        in_burst_trailing.set(false);
        (fit_trailing)();
    });
    let pending_fit: Rc<Cell<Option<i32>>> = Rc::new(Cell::new(None));
    let debounce_window = resize_window.clone();
    let pending_debounce = Rc::clone(&pending_fit);
    let fit_leading = Rc::clone(&fit_now);
    let resize_callback = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        if !in_burst.get() {
            in_burst.set(true);
            (fit_leading)();
        }
        if let Some(handle) = pending_debounce.take() {
            debounce_window.clear_timeout_with_handle(handle);
        }
        if let Ok(handle) = debounce_window.set_timeout_with_callback_and_timeout_and_arguments_0(
            do_fit.as_ref().unchecked_ref(),
            SETTLE_MS,
        ) {
            pending_debounce.set(Some(handle));
        }
    });
    if resize_window
        .add_event_listener_with_callback("resize", resize_callback.as_ref().unchecked_ref())
        .is_err()
    {
        connection.shutdown();
        renderer.dispose();
        return Err(TerminalMountError::ResizeListener);
    }

    // Overlay keyboards resize VisualViewport without firing window resize.
    let visual_viewport = resize_window.visual_viewport();
    if let Some(visual_viewport) = &visual_viewport {
        let _ = visual_viewport
            .add_event_listener_with_callback("resize", resize_callback.as_ref().unchecked_ref());
    }

    // Shared chrome uses renderer and socket capabilities without owning either resource.
    let focus_renderer = Rc::clone(&renderer);
    let focus = SendWrapper::new(Rc::new(move || {
        focus_renderer.focus();
    }) as Rc<dyn Fn()>);
    let paste_renderer = Rc::clone(&renderer);
    let paste =
        SendWrapper::new(Rc::new(move |text: &str| paste_renderer.paste(text)) as Rc<dyn Fn(&str)>);
    let dimensions_renderer = Rc::clone(&renderer);
    let dimensions =
        SendWrapper::new(Rc::new(move || dimensions_renderer.dims()) as Rc<dyn Fn() -> (u16, u16)>);
    let selection_renderer = Rc::clone(&renderer);
    let select = SendWrapper::new(Rc::new(move |anchor, focus| {
        let selection = to_xterm_selection(
            anchor,
            focus,
            selection_renderer.dims(),
            selection_renderer.viewport_y(),
        );
        selection_renderer.select(selection.column, selection.row, selection.length);
    }) as Rc<dyn Fn(TerminalGridCell, TerminalGridCell)>);
    let selection_text_renderer = Rc::clone(&renderer);
    let selection_text = SendWrapper::new(
        Rc::new(move || selection_text_renderer.selection_text()) as Rc<dyn Fn() -> String>,
    );
    let clear_selection_renderer = Rc::clone(&renderer);
    let clear_selection =
        SendWrapper::new(
            Rc::new(move || clear_selection_renderer.clear_selection()) as Rc<dyn Fn()>
        );
    let mounted_capabilities = MountedTerminalCapabilities {
        send: SendWrapper::new(connection.binary_sink()),
        focus,
        paste,
        scroll_wheel: SendWrapper::new(wheel_sink(Rc::clone(&renderer), connection.binary_sink())),
        dimensions,
        mouse_tracking: SendWrapper::new(tracking_sink(Rc::clone(&renderer))),
        select,
        selection_text,
        clear_selection,
    };
    terminal_session_state
        .mounted_capabilities
        .set(Some(mounted_capabilities));

    // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
    let wrapped_renderer = SendWrapper::new(renderer);
    let wrapped_connection = SendWrapper::new(connection);
    let wrapped_resize_window = SendWrapper::new(resize_window);
    let wrapped_visual_viewport = SendWrapper::new(visual_viewport);
    let wrapped_resize_callback = SendWrapper::new(resize_callback);
    let wrapped_pending_fit = SendWrapper::new(pending_fit);
    Ok(Box::new(move || {
        terminal_session_state.mounted_capabilities.set(None);
        terminal_session_state.armed_modifier.set(None);
        terminal_session_state.attach_mode.set(None);
        wrapped_connection.shutdown();
        wrapped_renderer.dispose();
        // Remove browser listeners before dropping their callback trampoline.
        wrapped_resize_window
            .remove_event_listener_with_callback(
                "resize",
                wrapped_resize_callback.as_ref().unchecked_ref(),
            )
            .ok();
        if let Some(visual_viewport) = wrapped_visual_viewport.as_ref() {
            visual_viewport
                .remove_event_listener_with_callback(
                    "resize",
                    wrapped_resize_callback.as_ref().unchecked_ref(),
                )
                .ok();
        }
        // Cancel pending work before dropping the callback it targets.
        if let Some(handle) = Cell::take(&wrapped_pending_fit) {
            wrapped_resize_window.clear_timeout_with_handle(handle);
        }
        drop(wrapped_pending_fit);
        drop(wrapped_visual_viewport);
        drop(wrapped_resize_callback);
        drop(wrapped_connection);
        drop(wrapped_resize_window);
        drop(wrapped_renderer);
    }))
}
