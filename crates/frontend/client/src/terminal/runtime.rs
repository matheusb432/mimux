use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use js_sys::Uint8Array;
use leptos::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::MessageEvent;
use wire::terminal::{
    TerminalClientMessage, TerminalServerMessage, decode_terminal_server_message,
};

use super::{
    render::{TerminalConfig, TerminalRenderer, make_renderer},
    selection::{VisibleCell, to_xterm_selection},
};
use crate::{
    app::TermInput,
    conn::{BinarySink, Conn, ConnConfig, ConnHandle},
    transport::term_ws_url,
};

pub(super) type Teardown = Box<dyn FnOnce()>;
pub(super) type TeardownHolder = Rc<RefCell<Option<Teardown>>>;

/// Waits for Maple Mono before xterm measures its cell width.
///
/// Font loading is best-effort so a missing font cannot block terminal mount.
pub(super) async fn await_terminal_font() {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let _ = wasm_bindgen_futures::JsFuture::from(doc.fonts().load("1em 'Maple Mono'")).await;
}
/// Routes wheel ticks to SGR reporting or local scrollback using the live mouse mode.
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

/// Sends one SGR wheel report per requested tick.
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

fn tracking_sink(
    renderer: Rc<dyn TerminalRenderer>,
) -> Rc<dyn Fn() -> crate::input::mouse::MouseTracking> {
    Rc::new(move || renderer.mouse_tracking())
}

/// Mounts the renderer and PTY connection and returns their ordered teardown.
#[expect(
    clippy::too_many_lines,
    reason = "one browser resource lifecycle owns socket, resize, visibility, input, and teardown"
)]
pub(super) fn mount_terminal(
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

    // The byte sink follows socket replacement, so input survives reconnects and iOS resume
    // recovery.
    let attach_mode = term_input.attach_mode;
    let label_id = name.to_string();

    // Application heartbeats require explicit acknowledgements; WebSocket Pong frames do not count
    // for liveness.
    let r_frame = Rc::clone(&r);
    let on_frame = Box::new(move |handle: &ConnHandle, e: &MessageEvent| {
        let data = e.data();
        if let Ok(buf) = data.clone().dyn_into::<js_sys::ArrayBuffer>() {
            r_frame.write(&Uint8Array::new(&buf).to_vec());
            return;
        }
        let Some(text) = data.as_string() else { return };
        match decode_terminal_server_message(&text) {
            Some(TerminalServerMessage::Mode { attach }) => {
                attach_mode.set(Some(attach));
            }
            Some(TerminalServerMessage::Cwd { label }) => {
                let id = label_id.clone();
                labels.update(|m| {
                    m.insert(id, label);
                });
            }
            Some(TerminalServerMessage::Heartbeat) => {
                handle.send_msg(&TerminalClientMessage::HeartbeatAck);
            }
            None => {}
        }
    }) as Box<dyn Fn(&ConnHandle, &MessageEvent)>;

    // Reconnect may follow a resize or resolve to a different mode, so clear mode and fit again.
    let r_open = Rc::clone(&r);
    let on_open = Box::new(move |handle: &ConnHandle| {
        attach_mode.set(None);
        let (cols, rows) = r_open.fit();
        handle.send_msg(&TerminalClientMessage::Resize { cols, rows });
    }) as Box<dyn Fn(&ConnHandle)>;

    let conn = Conn::start(ConnConfig {
        url: Box::new(move || url.clone()),
        on_frame,
        on_open,
        // Terminal reconnects are transparent; this view has no connection-state chrome.
        on_state: Box::new(|_| {}),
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

    // Keyboard animation emits resize events every frame, while fit performs synchronous layout.
    // Fit once at burst start to keep the cursor visible, then once after the burst to avoid WebKit
    // jank.
    let r_resize = Rc::clone(&r);
    let conn_resize = conn.clone();
    let fit_now = Rc::new(move || {
        let (cols, rows) = r_resize.fit();
        conn_resize.send_msg(&TerminalClientMessage::Resize { cols, rows });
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

    // Overlay keyboards resize VisualViewport without firing window resize.
    let vv_resize = win_resize.visual_viewport();
    if let Some(vv) = &vv_resize {
        let _ = vv.add_event_listener_with_callback("resize", onresize.as_ref().unchecked_ref());
    }

    // Shared chrome uses renderer and socket capabilities without owning either resource.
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
        let r_select = Rc::clone(&r);
        term_input
            .select
            .set(Some(SendWrapper::new(Rc::new(move |anchor, focus| {
                let selection =
                    to_xterm_selection(anchor, focus, r_select.dims(), r_select.viewport_y());
                r_select.select(selection.column, selection.row, selection.length);
            })
                as Rc<dyn Fn(VisibleCell, VisibleCell)>)));
        let r_selection_text = Rc::clone(&r);
        term_input
            .selection_text
            .set(Some(SendWrapper::new(
                Rc::new(move || r_selection_text.selection_text()) as Rc<dyn Fn() -> String>,
            )));
        let r_clear_selection = Rc::clone(&r);
        term_input
            .clear_selection
            .set(Some(SendWrapper::new(
                Rc::new(move || r_clear_selection.clear_selection()) as Rc<dyn Fn()>,
            )));
    }

    let sw_send_clear = term_input.send;
    let sw_scroll_clear = term_input.scroll;
    let sw_focus_clear = term_input.focus;
    let sw_armed_clear = term_input.armed;
    let sw_wheel_clear = term_input.scroll_wheel;
    let sw_dims_clear = term_input.dims;
    let sw_mode_clear = term_input.attach_mode;
    let sw_mouse_clear = term_input.mouse_tracking;
    let sw_select_clear = term_input.select;
    let sw_selection_text_clear = term_input.selection_text;
    let sw_clear_selection_clear = term_input.clear_selection;

    // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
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
        sw_select_clear.set(None);
        sw_selection_text_clear.set(None);
        sw_clear_selection_clear.set(None);
        sw_conn.shutdown();
        sw_r.dispose();
        // Remove browser listeners before dropping their callback trampoline.
        sw_win_resize
            .remove_event_listener_with_callback("resize", sw_resize.as_ref().unchecked_ref())
            .ok();
        if let Some(vv) = sw_vv_resize.as_ref() {
            vv.remove_event_listener_with_callback("resize", sw_resize.as_ref().unchecked_ref())
                .ok();
        }
        // Cancel pending work before dropping the callback it targets.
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
