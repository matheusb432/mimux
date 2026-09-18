use leptos::prelude::*;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_navigate},
};
use wasm_bindgen::JsValue;

use super::UnsavedChanges;

const HISTORY_INDEX: &str = "mimuxNavigationIndex";

#[derive(Clone, Copy)]
struct NavigationHistory {
    index: StoredValue<i32>,
    traversal: StoredValue<HistoryTraversal>,
}

impl NavigationHistory {
    fn confirm(self, delta: i32) {
        let Some(history) = web_sys::window().and_then(|window| window.history().ok()) else {
            return;
        };
        self.traversal.set_value(HistoryTraversal::Confirmed);
        let _ = history.go_with_delta(delta);
    }
}

#[derive(Clone, Copy, Default)]
enum HistoryTraversal {
    #[default]
    Idle,
    Restoring {
        delta: i32,
    },
    Confirmed,
}

fn history_index(history: &web_sys::History) -> Option<i32> {
    let state = history.state().ok()?;
    let index = js_sys::Reflect::get(&state, &JsValue::from_str(HISTORY_INDEX)).ok()?;
    index.as_string()?.parse().ok()
}

fn record_history_index(index: i32) {
    let Some(history) = web_sys::window().and_then(|window| window.history().ok()) else {
        return;
    };
    let state = history.state().unwrap_or(JsValue::UNDEFINED);
    let state = if history_index(&history).is_some() {
        js_sys::Reflect::get(&state, &JsValue::from_str("routerState"))
            .unwrap_or(JsValue::UNDEFINED)
    } else {
        state
    };
    // Keep the router's state alongside the position used to undo a blocked traversal.
    let entry = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&entry, &JsValue::from_str("routerState"), &state);
    let _ = js_sys::Reflect::set(
        &entry,
        &JsValue::from_str(HISTORY_INDEX),
        &JsValue::from_str(&index.to_string()),
    );
    let _ = history.replace_state_with_url(&entry, "", None);
}

pub(super) fn provide_navigation_history(guard: UnsavedChanges) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(history) = window.history() else {
        return;
    };
    let index = history_index(&history).unwrap_or_default();
    record_history_index(index);
    let navigation = NavigationHistory {
        index: StoredValue::new(index),
        traversal: StoredValue::new(HistoryTraversal::Idle),
    };
    provide_context(navigation);
    let listener = window_event_listener(leptos::ev::popstate, move |event| {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Ok(history) = window.history() else {
            return;
        };
        let Some(destination) = history_index(&history) else {
            return;
        };
        match navigation.traversal.get_value() {
            HistoryTraversal::Restoring { delta } => {
                event.stop_immediate_propagation();
                navigation.traversal.set_value(HistoryTraversal::Idle);
                guard.confirm_if(true, Callback::new(move |()| navigation.confirm(delta)));
            }
            HistoryTraversal::Confirmed => {
                navigation.traversal.set_value(HistoryTraversal::Idle);
                navigation.index.set_value(destination);
            }
            HistoryTraversal::Idle => {
                let delta = destination - navigation.index.get_value();
                if delta != 0 && untrack(move || guard.is_dirty()) {
                    event.stop_immediate_propagation();
                    navigation
                        .traversal
                        .set_value(HistoryTraversal::Restoring { delta });
                    let _ = history.go_with_delta(-delta);
                } else {
                    navigation.index.set_value(destination);
                }
            }
        }
    });
    on_cleanup(move || listener.remove());
}

pub(crate) fn use_guarded_navigate()
-> impl Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static {
    let navigate = use_navigate();
    let location = use_location();
    let guard = use_context::<UnsavedChanges>();
    let history = use_context::<NavigationHistory>();
    move |path, options| {
        let path = path.to_owned();
        let current = format!(
            "{}{}{}",
            location.pathname.get_untracked(),
            if location.search.get_untracked().is_empty() {
                String::new()
            } else {
                format!("?{}", location.search.get_untracked())
            },
            location.hash.get_untracked()
        );
        let dirty = guard.is_some_and(|guard| path != current && untrack(move || guard.is_dirty()));
        let navigate = navigate.clone();
        let push = !options.replace && path != current;
        let action = Callback::new(move |()| {
            navigate(&path, options.clone());
            if let Some(history) = history {
                let index = history.index.get_value() + i32::from(push);
                history.index.set_value(index);
                record_history_index(index);
            }
        });
        if let Some(guard) = guard {
            guard.confirm_if(dirty, action);
        } else {
            action.run(());
        }
    }
}
