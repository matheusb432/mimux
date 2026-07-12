//! Client-side fetches for the tab-profiles store. The GET degrades to `None`
//! (the screen shows "loading…"); the three mutations return `Result` so a
//! rejection's reason can reach a toast instead of vanishing.

use thiserror::Error;
use wire::{AddActiveTab, SetActiveProfile, TabProfilesConfig};

/// A failed tab-profiles write, carried to an error toast via `Display`.
#[derive(Debug, Clone, Error)]
pub enum ApiError {
    #[error("network error — is the box reachable?")]
    Transport,
    #[error("{message}")]
    Server { status: u16, message: String },
    #[error("unexpected response from the server")]
    Decode,
}

pub async fn fetch_tab_profiles() -> Option<TabProfilesConfig> {
    gloo_net::http::Request::get("/tab-profiles")
        .send()
        .await
        .ok()?
        .json::<TabProfilesConfig>()
        .await
        .ok()
}

pub async fn replace_tab_profiles(
    config: &TabProfilesConfig,
) -> Result<TabProfilesConfig, ApiError> {
    let req = gloo_net::http::Request::put("/tab-profiles")
        .json(config)
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

pub async fn set_active_profile(profile: &str) -> Result<TabProfilesConfig, ApiError> {
    let req = gloo_net::http::Request::post("/tab-profiles/active")
        .json(&SetActiveProfile {
            profile: profile.to_string(),
        })
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

pub async fn add_active_tab(tab: &str) -> Result<TabProfilesConfig, ApiError> {
    let req = gloo_net::http::Request::post("/tab-profiles/active/tabs")
        .json(&AddActiveTab {
            tab: tab.to_string(),
        })
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

/// Sends `req`, mapping a non-2xx into [`ApiError::Server`] carrying the
/// response body (the server returns its 400 reason as plain text).
async fn send_expecting_config(
    req: gloo_net::http::Request,
) -> Result<TabProfilesConfig, ApiError> {
    let resp = req.send().await.map_err(|_| ApiError::Transport)?;
    if !resp.ok() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let message = if body.trim().is_empty() {
            format!("server error ({status})")
        } else {
            body
        };
        return Err(ApiError::Server { status, message });
    }
    resp.json::<TabProfilesConfig>()
        .await
        .map_err(|_| ApiError::Decode)
}
