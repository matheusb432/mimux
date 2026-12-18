use leptos::prelude::*;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_navigate},
    location::State,
};
use wasm_bindgen::JsValue;

use super::UnsavedChanges;
use crate::shared::view_transition::{self, SwitchAnimation};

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
    if !state.is_object() {
        return None;
    }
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
        if view_transition::replaying_popstate() {
            return;
        }
        // History already moved. A pending push would replace that destination.
        view_transition::cancel_switch();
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
                let delta = destination - navigation.index.get_value();
                navigation.index.set_value(destination);
                view_transition::replay_popstate_in_switch(
                    &event,
                    SwitchAnimation::for_history_delta(delta),
                );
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
                    view_transition::replay_popstate_in_switch(
                        &event,
                        SwitchAnimation::for_history_delta(delta),
                    );
                }
            }
        }
    });
    on_cleanup(move || listener.remove());
}

fn record_navigation(history: Option<NavigationHistory>, push: Option<(&str, State)>) {
    if let Some(history) = history {
        let index = history.index.get_value() + i32::from(push.is_some());
        if let Some((path, state)) = push {
            repair_missing_push(path, &state);
        }
        history.index.set_value(index);
        record_history_index(index);
    }
}

// After Back, Forward, Back, Leptos can mistake the forward entry for the current
// one and render its route without pushing its URL. A real push replaces our index.
fn repair_missing_push(path: &str, state: &State) {
    let window = window();
    let Ok(history) = window.history() else {
        return;
    };
    let location = window.location();
    if history_index(&history).is_some()
        && let (Ok(current), Ok(search)) = (location.pathname(), location.search())
        && needs_internal_push(path, &format!("{current}{search}"))
    {
        let _ = history.push_state_with_url(&state.to_js_value(), "", Some(path));
    }
}

fn needs_internal_push(path: &str, current: &str) -> bool {
    path != current
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['#', '\\'])
}

pub(crate) fn use_guarded_navigate()
-> impl Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static {
    let navigate = use_switching_navigate();
    move |path, options| navigate(path, options, None)
}

/// Navigates as [`use_guarded_navigate`] does, animating the navigation once it is confirmed;
/// inside [`view_transition::as_back`] a push pops instead.
pub(crate) fn use_switching_navigate()
-> impl Fn(&str, NavigateOptions, Option<SwitchAnimation>) + Clone + Send + Sync + 'static {
    let navigate = use_navigate();
    let location = use_location();
    let guard = use_context::<UnsavedChanges>();
    let history = use_context::<NavigationHistory>();
    move |path, options, animation| {
        // A double tap can arrive before the first transition has updated the URL.
        // Compare against the committed destination so the history index follows the router.
        view_transition::flush_pending();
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
        let changed = path != current;
        let animation = view_transition::directed(animation).filter(|_| changed);
        let dirty = changed && guard.is_some_and(|guard| untrack(move || guard.is_dirty()));
        let navigate = navigate.clone();
        let push = !options.replace && changed;
        let action = Callback::new(move |()| {
            let navigate = navigate.clone();
            let path = path.clone();
            let options = options.clone();
            view_transition::switch_with(animation, move || {
                let push = push.then(|| (path.as_str(), options.state.clone()));
                navigate(&path, options);
                record_navigation(history, push);
            });
        });
        if let Some(guard) = guard {
            guard.confirm_if(dirty, action);
        } else {
            action.run(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::needs_internal_push;

    #[test]
    fn repairs_changed_internal_paths_and_queries_without_replaying_current_or_external_urls() {
        assert!(needs_internal_push("/settings", "/"));
        assert!(needs_internal_push(
            "/terminal?name=ink",
            "/terminal?name=elm"
        ));
        for path in [
            "/settings",
            "/settings#profile",
            "system",
            "https://example.org/",
            "//example.org/",
            "/\\example.org/",
        ] {
            assert!(!needs_internal_push(path, "/settings"), "{path}");
        }
    }
}
