//! Terminal app-bar swipe gesture, as a repo-local Leptos hook.

use std::{cell::Cell, rc::Rc};

use leptos::{html, prelude::*};
use leptos_use::use_event_listener;
use wasm_bindgen::JsCast;

use crate::app::{Nav, OpenTerms, Route};

/// Attach the terminal app-bar swipe to `bar`: a horizontal drag cycles the
/// active session; a downward drag blurs the focused element to dismiss the
/// soft keyboard. Taps (< 40px in both axes) are ignored. Logic moved verbatim
/// from the former inline `TermAppBar` handlers.
pub fn use_session_swipe(bar: NodeRef<html::Div>, active: String) {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let open = use_context::<OpenTerms>().expect("OpenTerms ctx").0;
    let start = Rc::new(Cell::new((0.0_f64, 0.0_f64)));

    {
        let start = start.clone();
        let _ = use_event_listener(
            bar,
            leptos::ev::touchstart,
            move |ev: web_sys::TouchEvent| {
                if let Some(t) = ev.touches().get(0) {
                    start.set((f64::from(t.client_x()), f64::from(t.client_y())));
                }
            },
        );
    }

    let _ = use_event_listener(bar, leptos::ev::touchend, move |ev: web_sys::TouchEvent| {
        let Some(t) = ev.changed_touches().get(0) else {
            return;
        };
        let (sx, sy) = start.get();
        let dx = f64::from(t.client_x()) - sx;
        let dy = f64::from(t.client_y()) - sy;
        if dx.abs() < 40.0 && dy.abs() < 40.0 {
            return; // tap, not a swipe
        }
        if dx.abs() >= dy.abs() {
            if let Some(next) =
                crate::terminal::tabs::step_session(&open.get_untracked(), &active, dx < 0.0)
            {
                nav.set(Route::Term {
                    name: next,
                    cwd: None,
                });
            }
        } else if dy > 0.0
            && let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Some(el) = doc.active_element()
        {
            let _ = el.unchecked_into::<web_sys::HtmlElement>().blur();
        }
    });
}
