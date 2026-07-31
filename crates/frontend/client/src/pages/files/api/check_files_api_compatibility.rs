use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};

use crate::shared::http::{HttpClient, HttpResponse};

const API_VERSION_HEADER: &str = "x-mimux-files-api-version";
const API_VERSION_V2: &str = "2";
const COMPATIBILITY_PATH: &str = "/fs/v2/compatibility";
const RELOAD_ATTEMPT_KEY: &str = "mimux-files-api-v2-reload-attempted";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::pages::files) enum CompatibilityState {
    Compatible,
    Reloading,
    Recovery,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CompatibilityDecision {
    Compatible,
    Reload,
    Recovery,
}

pub(in crate::pages::files) fn check_files_api_compatibility_query()
-> QueryScopeLocal<(), CompatibilityState> {
    QueryScopeLocal::new(check_files_api_compatibility)
        .with_options(QueryOptions::new().with_stale_time(Duration::ZERO))
}

pub(in crate::pages::files) fn use_check_files_api_compatibility()
-> LocalResource<CompatibilityState> {
    expect_context::<QueryClient>().local_resource(check_files_api_compatibility_query(), || ())
}

async fn check_files_api_compatibility() -> CompatibilityState {
    let Ok(response) = expect_context::<HttpClient>()
        .get_response(COMPATIBILITY_PATH)
        .await
    else {
        return CompatibilityState::Unavailable;
    };
    let version = response.header(API_VERSION_HEADER);
    let reload_attempted = reload_attempted().unwrap_or(true);
    match compatibility_decision(version, reload_attempted) {
        CompatibilityDecision::Compatible => {
            clear_reload_attempt();
            CompatibilityState::Compatible
        }
        CompatibilityDecision::Reload => start_reload(),
        CompatibilityDecision::Recovery => CompatibilityState::Recovery,
    }
}

pub(super) fn accept_response(response: &HttpResponse) -> bool {
    if response.header(API_VERSION_HEADER) == Some(API_VERSION_V2) {
        clear_reload_attempt();
        true
    } else {
        let _ = start_reload();
        false
    }
}

pub(in crate::pages::files) fn retry_reload() {
    clear_reload_attempt();
    if let Some(window) = web_sys::window() {
        let _ = replace_with_application_entry(&window);
    }
}

fn compatibility_decision(
    server_version: Option<&str>,
    reload_attempted: bool,
) -> CompatibilityDecision {
    if server_version == Some(API_VERSION_V2) {
        CompatibilityDecision::Compatible
    } else if reload_attempted {
        CompatibilityDecision::Recovery
    } else {
        CompatibilityDecision::Reload
    }
}

fn start_reload() -> CompatibilityState {
    let Some(storage) = session_storage() else {
        return CompatibilityState::Recovery;
    };
    if storage.set_item(RELOAD_ATTEMPT_KEY, "1").is_err() {
        return CompatibilityState::Recovery;
    }
    let Some(window) = web_sys::window() else {
        return CompatibilityState::Recovery;
    };
    if replace_with_application_entry(&window).is_ok() {
        CompatibilityState::Reloading
    } else {
        CompatibilityState::Recovery
    }
}

fn replace_with_application_entry(window: &web_sys::Window) -> Result<(), wasm_bindgen::JsValue> {
    let origin = window.location().origin()?;
    window.location().replace(&origin)
}

fn reload_attempted() -> Option<bool> {
    session_storage()?
        .get_item(RELOAD_ATTEMPT_KEY)
        .ok()
        .map(|value| value.is_some())
}

fn clear_reload_attempt() {
    if let Some(storage) = session_storage() {
        let _ = storage.remove_item(RELOAD_ATTEMPT_KEY);
    }
}

fn session_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_version_and_reload_attempt_select_a_bounded_action() {
        assert_eq!(
            compatibility_decision(Some("2"), false),
            CompatibilityDecision::Compatible
        );
        assert_eq!(
            compatibility_decision(None, false),
            CompatibilityDecision::Reload
        );
        assert_eq!(
            compatibility_decision(Some("1"), false),
            CompatibilityDecision::Reload
        );
        assert_eq!(
            compatibility_decision(None, true),
            CompatibilityDecision::Recovery
        );
    }

    #[test]
    fn compatibility_constants_use_the_mimux_namespace() {
        assert_eq!(API_VERSION_HEADER, "x-mimux-files-api-version");
        assert_eq!(RELOAD_ATTEMPT_KEY, "mimux-files-api-v2-reload-attempted");
    }
}
