//! Drives the running mimux-gui session window through its settings bus; it never starts one.

use std::fmt::Write as _;

use mimux_models::SessionName;
use mimux_wire::ghostty::{Action, State};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, connection::Server, vocabulary};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameters {
    action: GuiAction,
    /// For open and close: the tab's session.
    session: Option<String>,
    /// For open and close: the session's configured host; omit for this box.
    host: Option<String>,
    /// For profile: the profile to show, by name or ID.
    profile: Option<String>,
}

/// state reads the window; open and close a tab; profile switches profile; refresh reloads it.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum GuiAction {
    State,
    Open,
    Close,
    Profile,
    Refresh,
}

/// What the window is asked, decoded from the parameters.
enum Request {
    Action(Action),
    /// Switches to a profile the window's own catalog names.
    Profile(String),
}

impl TryFrom<Parameters> for Request {
    type Error = ToolError;

    fn try_from(parameters: Parameters) -> Result<Self, Self::Error> {
        let session = || {
            let raw = parameters.session.as_deref().ok_or_else(|| {
                ToolError::InvalidInput("action=open and action=close need session".to_owned())
            })?;
            SessionName::try_new(raw.to_owned())
                .map_err(|error| ToolError::InvalidInput(error.to_string()))
        };
        let host = || {
            parameters
                .host
                .as_deref()
                .map(|host| vocabulary::parse_host(host).map(|host| host.to_string()))
                .transpose()
        };
        Ok(match parameters.action {
            GuiAction::State => Self::Action(Action::State),
            GuiAction::Refresh => Self::Action(Action::Refresh),
            GuiAction::Open => Self::Action(Action::Open {
                session: session()?.to_string(),
                host: host()?,
            }),
            GuiAction::Close => Self::Action(Action::Close {
                session: session()?.to_string(),
                host: host()?,
            }),
            GuiAction::Profile => Self::Profile(parameters.profile.clone().ok_or_else(|| {
                ToolError::InvalidInput("action=profile needs profile".to_owned())
            })?),
        })
    }
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let request = Request::try_from(parameters)?;
    let port = server.port()?;
    send(port, request).await
}

#[cfg(target_os = "linux")]
async fn send(
    port: mimux_models::connections::ConfiguredServerPort,
    request: Request,
) -> Result<String, ToolError> {
    use mimux_client::desktop_bus::{self, DesktopRequestError};

    let failed = |error: DesktopRequestError| match error {
        DesktopRequestError::NotRunning => ToolError::Refused(
            "mimux-gui is not running; it opens only when the user starts it".to_owned(),
        ),
        error => ToolError::Refused(format!(
            "{error}; retry, or ask the user to restart mimux-gui"
        )),
    };
    let action = match request {
        Request::Action(action) => action,
        Request::Profile(profile) => {
            let state = desktop_bus::state(port).await.map_err(failed)?;
            Action::Profile {
                profile: profile_id(&state, &profile)?,
            }
        }
    };
    let state = desktop_bus::send(port, &action).await.map_err(failed)?;
    Ok(render(&state))
}

#[cfg(not(target_os = "linux"))]
async fn send(
    _port: mimux_models::connections::ConfiguredServerPort,
    _request: Request,
) -> Result<String, ToolError> {
    Err(ToolError::Refused(
        "mimux-gui runs only on Linux".to_owned(),
    ))
}

/// The ID of the profile named `profile`, by name or ID, among those the window offers.
fn profile_id(state: &State, profile: &str) -> Result<i64, ToolError> {
    state
        .catalog
        .profiles
        .iter()
        .find(|entry| entry.name == profile || entry.id.to_string() == profile)
        .map(|entry| entry.id)
        .ok_or_else(|| {
            let names = state
                .catalog
                .profiles
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>();
            ToolError::InvalidInput(format!(
                "mimux-gui has no profile {profile:?}; it offers {}",
                names.join(", ")
            ))
        })
}

fn render(state: &State) -> String {
    let mut text = String::new();
    match state
        .catalog
        .profiles
        .iter()
        .find(|entry| entry.id == state.profile)
    {
        Some(profile) => {
            let _ = writeln!(text, "profile: {} (id {})", profile.name, profile.id);
        }
        None => {
            let _ = writeln!(text, "profile: id {}", state.profile);
        }
    }
    if state.connected {
        text.push_str("server: connected\n");
    } else {
        let _ = writeln!(
            text,
            "server: disconnected: {}",
            vocabulary::reason_text(&state.message)
        );
    }
    for session in &state.tabs {
        let detached = if state.stopped.contains(session) {
            " detached"
        } else {
            ""
        };
        let _ = writeln!(text, "tab: {session}{detached}");
    }
    for tab in &state.remote_tabs {
        let detached = if state.remote_stopped.contains(tab) {
            " detached"
        } else {
            ""
        };
        let _ = writeln!(text, "tab: {} host={}{detached}", tab.session, tab.host);
    }
    for offline in &state.offline_hosts {
        let _ = writeln!(
            text,
            "host: {} not answering: {}",
            offline.host,
            vocabulary::reason_text(&offline.reason)
        );
    }
    if state.previewing {
        text.push_str("appearance: previewing unsaved changes\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        TerminalTabTitleMode,
        ghostty::{Appearance, InheritedAppearance, config::ShaderFrameRate},
    };
    use mimux_wire::ghostty::{Catalog, OfflineHost, ProfileEntry, RemoteSessionEntry};

    use super::*;

    fn profile(id: i64, name: &str) -> ProfileEntry {
        ProfileEntry {
            id,
            name: name.to_owned(),
            color: String::new(),
        }
    }

    fn state() -> State {
        State {
            schema_version: 1,
            profile: 2,
            catalog: Catalog {
                profiles: vec![profile(1, "Main"), profile(2, "Work")],
                sessions: Vec::new(),
            },
            tabs: vec!["mux".to_owned(), "notes".to_owned()],
            stopped: vec!["notes".to_owned()],
            connected: true,
            message: String::new(),
            appearance: Appearance::default(),
            inherited: InheritedAppearance {
                font: None,
                font_size_points: 12,
                theme: None,
                padding_points: 2,
                opacity_percent: 100,
                shaders: Vec::new(),
                animate: mimux_models::ghostty::config::CustomShaderAnimation::Focused,
                shader_fps: ShaderFrameRate::default(),
            },
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::Name,
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: Vec::new(),
        }
    }

    #[test]
    fn the_window_lists_its_profile_tabs_and_unreachable_hosts() {
        let state = State {
            remote_tabs: vec![RemoteSessionEntry {
                host: "gus".to_owned(),
                session: "mux".to_owned(),
            }],
            offline_hosts: vec![OfflineHost {
                host: "nas".to_owned(),
                reason: "timed out".to_owned(),
            }],
            ..state()
        };

        assert_eq!(
            render(&state),
            "profile: Work (id 2)\nserver: connected\ntab: mux\ntab: notes detached\n\
             tab: mux host=gus\nhost: nas not answering: timed out\n"
        );
    }

    #[test]
    fn profiles_resolve_by_name_or_id_among_the_windows_own() {
        let state = State {
            catalog: Catalog {
                profiles: vec![profile(7, "Main")],
                sessions: Vec::new(),
            },
            ..state()
        };

        assert_eq!(profile_id(&state, "Main").ok(), Some(7));
        assert_eq!(profile_id(&state, "7").ok(), Some(7));
        assert!(matches!(
            profile_id(&state, "Music"),
            Err(ToolError::InvalidInput(message)) if message.ends_with("it offers Main")
        ));
    }
}
