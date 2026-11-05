//! JSON contracts for the native desktop's state, actions, settings bus, and saved settings.

use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{Appearance, InheritedAppearance},
    terminal_catalog::{TerminalCatalog, search::SearchableSession},
};
use serde::{Deserialize, Serialize};

pub use self::appearance::appearance_config_text;

mod appearance;
pub mod config;
pub mod desktop_bus;
mod inherited;
mod tab_title_mode;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SavedSettings {
    pub profile: Option<i64>,
    #[serde(with = "appearance")]
    pub appearance: Appearance,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub profiles: Vec<ProfileEntry>,
    pub sessions: Vec<SessionEntry>,
}

impl From<&TerminalCatalog> for Catalog {
    fn from(catalog: &TerminalCatalog) -> Self {
        Self {
            profiles: catalog
                .profiles
                .iter()
                .map(|profile| ProfileEntry {
                    id: *profile.id().as_ref(),
                    name: profile.name().to_string(),
                    color: profile.appearance().color().rgb().to_string(),
                })
                .collect(),
            sessions: catalog
                .sessions
                .iter()
                .map(|entry| SessionEntry {
                    project: entry.project.to_string(),
                    project_name: entry.project_name.to_string(),
                    host: entry.session.host().map(ToString::to_string),
                    session: entry.session.name().to_string(),
                    color: entry.appearance.color().to_string(),
                    live: entry.live,
                    in_profile: entry.in_profile,
                    host_offer: entry.host_offer,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProfileEntry {
    pub id: i64,
    pub name: String,
    /// `#rrggbb`; empty from companions that predate it.
    #[serde(default)]
    pub color: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SessionEntry {
    pub project: String,
    pub project_name: String,
    pub session: String,
    pub live: bool,
    #[serde(default = "session_in_profile_default")]
    pub in_profile: bool,
    /// The project's `#rrggbb` color; empty from companions that predate it.
    #[serde(default)]
    pub color: String,
    /// The SSH host running the session; absent for this machine's sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The session the picker offers to start on `host`; the picker shows one host's offer per
    /// project. Absent from companions that predate it.
    #[serde(default)]
    pub host_offer: bool,
}

impl SearchableSession for SessionEntry {
    fn session_name(&self) -> &str {
        &self.session
    }

    fn project_key(&self) -> &str {
        &self.project
    }

    fn project_name(&self) -> &str {
        &self.project_name
    }

    fn host_name(&self) -> Option<&str> {
        self.host.as_deref()
    }

    fn is_host_offer(&self) -> bool {
        self.host_offer
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RemoteSessionEntry {
    pub host: String,
    pub session: String,
}

/// A configured host whose latest session listing failed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OfflineHost {
    pub host: String,
    pub reason: String,
}

const fn session_in_profile_default() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub schema_version: u32,
    pub profile: i64,
    pub catalog: Catalog,
    pub tabs: Vec<String>,
    pub stopped: Vec<String>,
    pub connected: bool,
    pub message: String,
    #[serde(with = "appearance")]
    pub appearance: Appearance,
    #[serde(with = "inherited")]
    pub inherited: InheritedAppearance,
    pub previewing: bool,
    pub preview_owner: Option<u32>,
    /// Absent from companions that predate it.
    #[serde(default, with = "tab_title_mode::TabTitleModeJson")]
    pub tab_title_mode: TerminalTabTitleMode,
    /// Tabs of sessions on other hosts; these lists are absent from companions that predate them.
    #[serde(default)]
    pub remote_tabs: Vec<RemoteSessionEntry>,
    #[serde(default)]
    pub remote_stopped: Vec<RemoteSessionEntry>,
    #[serde(default)]
    pub offline_hosts: Vec<OfflineHost>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    State,
    Refresh,
    Profile {
        profile: i64,
    },
    Open {
        session: String,
        /// Names the SSH host of a remote session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
    },
    Close {
        session: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
    },
    Kill {
        session: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
    },
    Preview {
        #[serde(with = "appearance")]
        appearance: Appearance,
        owner: u32,
    },
    Save {
        owner: u32,
    },
    Revert {
        owner: u32,
    },
}

#[cfg(test)]
mod tests {
    use mimux_models::ghostty::{
        FontFamily, FontSize, Opacity, Padding, ShaderPath, ShaderStack, Theme,
    };
    use serde_json::json;

    use super::*;

    #[test]
    fn local_entries_and_actions_omit_the_host() {
        let entry = SessionEntry {
            project: "MUX".to_owned(),
            project_name: "Mimux".to_owned(),
            session: "mux".to_owned(),
            live: true,
            in_profile: true,
            color: String::new(),
            host: None,
            host_offer: false,
        };
        assert!(serde_json::to_value(&entry).unwrap().get("host").is_none());
        let action = Action::Open {
            session: "mux".to_owned(),
            host: None,
        };
        assert_eq!(
            serde_json::to_value(action).unwrap(),
            json!({"action": "open", "session": "mux"})
        );
        let remote: Action = serde_json::from_value(
            json!({"action": "close", "session": "mux", "host": "notebook"}),
        )
        .unwrap();
        assert!(matches!(remote, Action::Close { host: Some(host), .. } if host == "notebook"));
    }

    #[test]
    fn older_companion_sessions_default_to_profile_membership() {
        let entry: SessionEntry = serde_json::from_value(json!({
            "project": "MUX", "project_name": "Mimux", "session": "mux", "live": true,
        }))
        .unwrap();
        assert!(entry.in_profile);
        assert!(!entry.host_offer);
        let outside = SessionEntry {
            in_profile: false,
            ..entry
        };
        assert_eq!(
            serde_json::from_value::<SessionEntry>(serde_json::to_value(&outside).unwrap())
                .unwrap(),
            outside
        );
    }

    fn shader() -> &'static str {
        if cfg!(windows) {
            r"C:\shader.glsl"
        } else {
            "/shader.glsl"
        }
    }

    #[test]
    fn appearance_json_omits_inherited_values_and_round_trips_choices() {
        let saved = SavedSettings::default();
        assert_eq!(
            serde_json::to_value(&saved).unwrap(),
            json!({"profile": null, "appearance": {}})
        );
        for value in [
            json!({}),
            json!({"appearance": {}}),
            json!({"appearance": {"theme": "", "shaders": null}}),
        ] {
            let decoded: SavedSettings = serde_json::from_value(value).unwrap();
            assert_eq!(decoded.appearance, Appearance::default());
            assert_eq!(decoded.profile, None);
        }

        let appearance = Appearance {
            font: Some(FontFamily::try_new("Fira Code".to_owned()).unwrap()),
            font_size: Some(FontSize::try_new(18).unwrap()),
            theme: Some(Theme::try_new("Dracula".to_owned()).unwrap()),
            padding: Some(Padding::try_new(16).unwrap()),
            opacity: Some(Opacity::try_new(80).unwrap()),
            shaders: Some(
                ShaderStack::try_new(vec![ShaderPath::try_new(shader().into()).unwrap()]).unwrap(),
            ),
            animate: Some(false),
            shader_fps: Some(mimux_models::ghostty::config::ShaderFrameRate::default()),
        };
        let action = Action::Preview {
            appearance: appearance.clone(),
            owner: 7,
        };
        let json = serde_json::to_value(action).unwrap();
        assert_eq!(
            json,
            json!({
                "action": "preview",
                "appearance": {
                    "font": "Fira Code",
                    "font_size": 18,
                    "theme": "Dracula",
                    "padding": 16,
                    "opacity": 80,
                    "shaders": [shader()],
                    "animate": false,
                    "shader_fps": "60",
                },
                "owner": 7,
            })
        );
        let decoded: Action = serde_json::from_value(json).unwrap();
        assert!(matches!(
            decoded,
            Action::Preview { appearance: actual, owner: 7 } if actual == appearance
        ));

        let off = Appearance {
            shaders: Some(ShaderStack::default()),
            ..Appearance::default()
        };
        let json = serde_json::to_value(SavedSettings {
            profile: Some(3),
            appearance: off.clone(),
        })
        .unwrap();
        assert_eq!(json, json!({"profile": 3, "appearance": {"shaders": []}}));
        let decoded: SavedSettings = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.appearance, off);
        let legacy: SavedSettings =
            serde_json::from_value(json!({"appearance": {"shader": "off"}})).unwrap();
        assert_eq!(legacy.appearance, off);
        let legacy: SavedSettings =
            serde_json::from_value(json!({"appearance": {"shader": {"file": shader()}}})).unwrap();
        assert_eq!(legacy.appearance.shaders, appearance.shaders);
    }

    #[test]
    fn appearance_decoding_rejects_invalid_values_in_settings_actions_and_state() {
        let state = State {
            schema_version: 1,
            profile: 7,
            catalog: Catalog::default(),
            tabs: Vec::new(),
            stopped: Vec::new(),
            connected: false,
            message: String::new(),
            appearance: Appearance::default(),
            inherited: InheritedAppearance {
                font: Some(FontFamily::try_new("Iosevka".to_owned()).unwrap()),
                font_size_points: 72,
                theme: None,
                padding_pixels: 2,
                opacity_percent: 10,
                shader_names: vec!["glow.glsl".to_owned()],
                animate: true,
                shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
            },
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::NameAndTerminal,
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: Vec::new(),
        };
        let state_json = serde_json::to_value(&state).unwrap();
        let state_decoded: State = serde_json::from_value(state_json.clone()).unwrap();
        assert_eq!(state_decoded.appearance, state.appearance);
        assert_eq!(state_decoded.inherited, state.inherited);

        for appearance in [
            json!({"font_size": 5}),
            json!({"font_size": 49}),
            json!({"padding": 65}),
            json!({"opacity": 19}),
            json!({"opacity": 101}),
            json!({"font": "   "}),
            json!({"font": "font\ncommand = unsafe"}),
            json!({"theme": "   "}),
            json!({"theme": "theme\ncommand = unsafe"}),
            json!({"theme": "é".repeat(2049)}),
            json!({"shader": {"file": "relative.glsl"}}),
            json!({"shader": {"file": "/shader\ncommand = unsafe"}}),
            json!({"shader": "/shader.glsl"}),
            json!({"shaders": ["relative.glsl"]}),
            json!({"shaders": [shader(), shader()]}),
            json!({"unknown": true}),
        ] {
            assert!(
                serde_json::from_value::<SavedSettings>(json!({
                    "appearance": appearance,
                }))
                .is_err()
            );
            assert!(
                serde_json::from_value::<Action>(json!({
                    "action": "preview",
                    "appearance": appearance,
                    "owner": 7,
                }))
                .is_err()
            );
            let mut state_json = state_json.clone();
            state_json["appearance"] = appearance;
            assert!(serde_json::from_value::<State>(state_json).is_err());
        }
        let mut state_json = state_json;
        state_json["inherited"]["theme"] = json!("theme\ncommand = unsafe");
        assert!(serde_json::from_value::<State>(state_json).is_err());
    }

    #[test]
    fn tab_title_modes_travel_by_name_and_default_for_older_companions() {
        let state = State {
            schema_version: 1,
            profile: 7,
            catalog: Catalog::default(),
            tabs: Vec::new(),
            stopped: Vec::new(),
            connected: false,
            message: String::new(),
            appearance: Appearance::default(),
            inherited: InheritedAppearance {
                font: None,
                font_size_points: 12,
                theme: None,
                padding_pixels: 2,
                opacity_percent: 100,
                shader_names: Vec::new(),
                animate: true,
                shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
            },
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::Terminal,
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: Vec::new(),
        };
        let mut state_json = serde_json::to_value(&state).unwrap();
        assert_eq!(state_json["tab_title_mode"], "terminal");
        let mut unknown = state_json.clone();
        unknown["tab_title_mode"] = json!("title");
        assert!(serde_json::from_value::<State>(unknown).is_err());
        state_json.as_object_mut().unwrap().remove("tab_title_mode");
        let older: State = serde_json::from_value(state_json).unwrap();
        assert_eq!(older.tab_title_mode, TerminalTabTitleMode::Name);
    }
}
