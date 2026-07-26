use gloo_net::http::{Request, Response};

const API_VERSION_HEADER: &str = "x-sapp-files-api-version";
const API_VERSION_V2: &str = "2";
const COMPATIBILITY_URL: &str = "/fs/v2/compatibility";
const RELOAD_ATTEMPT_KEY: &str = "sapp-files-api-v2-reload-attempted";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CompatibilityState {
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

pub(super) async fn check() -> CompatibilityState {
    let Ok(response) = Request::get(COMPATIBILITY_URL).send().await else {
        return CompatibilityState::Unavailable;
    };
    let version = response.headers().get(API_VERSION_HEADER);
    let reload_attempted = reload_attempted().unwrap_or(true);
    match compatibility_decision(version.as_deref(), reload_attempted) {
        CompatibilityDecision::Compatible => {
            clear_reload_attempt();
            CompatibilityState::Compatible
        }
        CompatibilityDecision::Reload => start_reload(),
        CompatibilityDecision::Recovery => CompatibilityState::Recovery,
    }
}

pub(super) fn accept_response(response: &Response) -> bool {
    if response.headers().get(API_VERSION_HEADER).as_deref() == Some(API_VERSION_V2) {
        clear_reload_attempt();
        true
    } else {
        let _ = start_reload();
        false
    }
}

pub(super) fn retry_reload() {
    clear_reload_attempt();
    if let Some(window) = web_sys::window() {
        let _ = window.location().reload();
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
    if window.location().reload().is_ok() {
        CompatibilityState::Reloading
    } else {
        CompatibilityState::Recovery
    }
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
}
