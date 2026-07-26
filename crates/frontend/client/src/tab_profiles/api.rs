//! HTTP client for server-persisted terminal profiles.
//!
//! Reads degrade to `None`; writes preserve server errors for toast reporting.

use models::TabProfiles;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use thiserror::Error;
use wire::{
    AddProfileTabsRequest, CreateTabProfileRequest, MoveTabProfileTabRequest, ProjectDto,
    SetActiveTabProfileRequest, SetTabProfileFileAccessRequest, TabProfilesDto,
};

/// A terminal-profile write failure suitable for user-facing reporting.
#[derive(Debug, Clone, Error)]
pub enum ApiError {
    #[error("network error - is the box reachable?")]
    Transport,
    #[error("{message}")]
    Server { status: u16, message: String },
    #[error("unexpected response from the server")]
    Decode,
}

pub async fn fetch_tab_profiles() -> Option<TabProfiles> {
    gloo_net::http::Request::get("/tab-profiles")
        .send()
        .await
        .ok()?
        .json::<TabProfilesDto>()
        .await
        .ok()?
        .try_into()
        .ok()
}

pub async fn fetch_projects() -> Option<Vec<ProjectDto>> {
    gloo_net::http::Request::get("/projects")
        .send()
        .await
        .ok()?
        .json::<Vec<ProjectDto>>()
        .await
        .ok()
}

pub async fn create_tab_profile(name: &str) -> Result<TabProfiles, ApiError> {
    let req = gloo_net::http::Request::post("/tab-profiles")
        .json(&CreateTabProfileRequest {
            name: name.to_string(),
        })
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

pub async fn delete_tab_profile(profile: &str) -> Result<TabProfiles, ApiError> {
    let request = gloo_net::http::Request::delete(&delete_profile_path(profile))
        .build()
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(request).await
}

pub async fn delete_tab(profile: &str, tab: &str) -> Result<TabProfiles, ApiError> {
    let request = gloo_net::http::Request::delete(&delete_tab_path(profile, tab))
        .build()
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(request).await
}

pub async fn add_profile_tabs(profile: &str, tabs: Vec<String>) -> Result<TabProfiles, ApiError> {
    let req = gloo_net::http::Request::post(&profile_tabs_path(profile))
        .json(&AddProfileTabsRequest { tabs })
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

pub async fn move_tab(command: &MoveTabProfileTabRequest) -> Result<TabProfiles, ApiError> {
    let req = gloo_net::http::Request::patch("/tab-profiles/tabs")
        .json(command)
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

pub async fn set_active_profile(profile: &str) -> Result<TabProfiles, ApiError> {
    let req = gloo_net::http::Request::post("/tab-profiles/active")
        .json(&SetActiveTabProfileRequest {
            profile: profile.to_string(),
        })
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

pub async fn set_file_access(
    profile: &str,
    all_files_enabled: bool,
) -> Result<TabProfiles, ApiError> {
    let req = gloo_net::http::Request::patch(&file_access_path(profile))
        .json(&SetTabProfileFileAccessRequest { all_files_enabled })
        .map_err(|_| ApiError::Transport)?;
    send_expecting_config(req).await
}

/// Sends a write request and preserves non-success response bodies.
async fn send_expecting_config(req: gloo_net::http::Request) -> Result<TabProfiles, ApiError> {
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
    resp.json::<TabProfilesDto>()
        .await
        .map_err(|_| ApiError::Decode)?
        .try_into()
        .map_err(|_| ApiError::Decode)
}

fn delete_profile_path(profile: &str) -> String {
    format!("/tab-profiles/{}", encode_path_segment(profile))
}

fn profile_tabs_path(profile: &str) -> String {
    format!("{}/tabs", delete_profile_path(profile))
}

fn file_access_path(profile: &str) -> String {
    format!("{}/file-access", delete_profile_path(profile))
}

fn delete_tab_path(profile: &str, tab: &str) -> String {
    format!(
        "{}/{}",
        profile_tabs_path(profile),
        encode_path_segment(tab)
    )
}

fn encode_path_segment(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_profile_path_encodes_one_dynamic_segment() {
        assert_eq!(
            delete_profile_path("work / focus"),
            "/tab-profiles/work%20%2F%20focus"
        );
    }

    #[test]
    fn delete_tab_path_encodes_profile_and_tab_segments_independently() {
        assert_eq!(
            delete_tab_path("work / focus", "project #1"),
            "/tab-profiles/work%20%2F%20focus/tabs/project%20%231"
        );
    }

    #[test]
    fn profile_tabs_path_encodes_one_dynamic_segment() {
        assert_eq!(
            profile_tabs_path("work / focus"),
            "/tab-profiles/work%20%2F%20focus/tabs"
        );
    }

    #[test]
    fn file_access_path_encodes_one_dynamic_segment() {
        assert_eq!(
            file_access_path("work / focus"),
            "/tab-profiles/work%20%2F%20focus/file-access"
        );
    }
}
