//! Holding a button still runs an action in place of its click: half a second without moving
//! more than a few pixels, after which the click that ends the press is swallowed.

use std::time::Duration;

use leptos::{
    ev, html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
};
use leptos_use_event_listener::{
    UseEventListenerOptions, use_event_listener, use_event_listener_with_options,
};

pub(crate) fn install(trigger: NodeRef<html::Button>, action: Option<Callback<()>>) {
    let Some(action) = action else {
        return;
    };
    let start = StoredValue::new(None::<(i32, i32)>);
    let pending = StoredValue::new(None::<TimeoutHandle>);
    let consumed = StoredValue::new(false);
    let cancel = move || {
        start.set_value(None);
        pending.update_value(|pending| {
            if let Some(timer) = pending.take() {
                timer.clear();
            }
        });
    };

    let _ = use_event_listener(trigger, ev::pointerdown, move |event| {
        cancel();
        consumed.set_value(false);
        if !event.is_primary() || event.button() != 0 {
            return;
        }
        start.set_value(Some((event.client_x(), event.client_y())));
        pending.set_value(
            set_timeout_with_handle(
                move || {
                    if start.get_value().is_some() {
                        consumed.set_value(true);
                        action.run(());
                    }
                },
                Duration::from_millis(500),
            )
            .ok(),
        );
    });
    let _ = use_event_listener(trigger, ev::pointermove, move |event| {
        if let Some((x, y)) = start.get_value()
            && ((event.client_x() - x).abs() >= 8 || (event.client_y() - y).abs() >= 8)
        {
            consumed.set_value(true);
            cancel();
        }
    });
    let _ = use_event_listener(trigger, ev::pointerup, move |_| cancel());
    let _ = use_event_listener(trigger, ev::pointercancel, move |_| cancel());
    let _ = use_event_listener(trigger, ev::pointerleave, move |_| cancel());
    let _ = use_event_listener_with_options(
        trigger,
        ev::click,
        move |event| {
            if event.detail() != 0 && consumed.get_value() {
                event.prevent_default();
                event.stop_immediate_propagation();
            }
            consumed.set_value(false);
        },
        UseEventListenerOptions::default().capture(true),
    );
    let _ = use_event_listener(trigger, ev::contextmenu, move |event| {
        event.prevent_default();
    });
    on_cleanup(move || {
        if let Some(Some(timer)) = pending.try_get_value() {
            timer.clear();
        }
    });
}
