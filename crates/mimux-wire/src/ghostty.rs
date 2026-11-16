//! JSON contracts for the native desktop's state, actions, settings bus, and saved settings.

use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{Appearance, InheritedAppearance},
    terminal_catalog::{TerminalCatalog, search::SearchableSession},
};
use serde::{Deserialize, Serialize};

pub use self::appearance::appearance_config_text;

mod animation;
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

/// The desktop's shared appearance preview file: the choices a preview shows, the editor process
/// that owns it, and the process that applied it, each with the start time `/proc/<id>/stat`
/// gives, so a later process reusing either id is not taken for them.
#[derive(Clone, Serialize, Deserialize)]
pub struct AppearancePreviewFile {
    /// The previewed choices, without a profile.
    pub appearance: SavedSettings,
    pub owner: u32,
    /// Absent from files that predate it.
    #[serde(default)]
    pub owner_start: Option<String>,
    pub process: u32,
    pub process_start: String,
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

    fn is_live(&self) -> bool {
        self.live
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
        /// Boxed, so the other actions stay small.
        #[serde(with = "appearance::boxed")]
        appearance: Box<Appearance>,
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
        FontFamily, FontSize, Opacity, Padding, ShaderPath, ShaderStack, Theme, WindowAppearance,
        config::{CustomShader, CustomShaderAnimation, ShaderFrameRate},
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

    #[test]
    fn shader_animation_keeps_ghosttys_first_two_modes_as_booleans_and_names_always() {
        use mimux_models::ghostty::DesktopWindow;

        for (animation, encoded, ghostty) in [
            (CustomShaderAnimation::Disabled, json!(false), "false"),
            (CustomShaderAnimation::Focused, json!(true), "true"),
            (CustomShaderAnimation::Always, json!("always"), "always"),
        ] {
            let mut appearance = Appearance::default();
            appearance.quake.animate = Some(animation);
            let json = serde_json::to_value(SavedSettings {
                profile: None,
                appearance: appearance.clone(),
            })
            .unwrap();
            assert_eq!(json["appearance"]["quake"]["animate"], encoded);
            let decoded: SavedSettings = serde_json::from_value(json).unwrap();
            assert_eq!(decoded.appearance, appearance);
            assert!(
                appearance_config_text(&appearance, DesktopWindow::Quake)
                    .contains(&format!("custom-shader-animation = {ghostty}\n"))
            );
        }
        assert!(
            serde_json::from_value::<SavedSettings>(
                json!({"appearance": {"animate": "sometimes"}})
            )
            .is_err()
        );
    }

    #[test]
    fn preview_files_keep_their_layout_and_one_without_an_owner_start_decodes() {
        let preview = AppearancePreviewFile {
            appearance: SavedSettings {
                profile: None,
                appearance: Appearance {
                    quake: WindowAppearance {
                        font_size: Some(FontSize::try_new(22).unwrap()),
                        ..WindowAppearance::default()
                    },
                    ..Appearance::default()
                },
            },
            owner: 41,
            owner_start: Some("9001".to_owned()),
            process: 42,
            process_start: "9002".to_owned(),
        };
        let json = serde_json::to_value(&preview).unwrap();
        assert_eq!(
            json,
            json!({
                "appearance": {"profile": null, "appearance": {"quake": {"font_size": 22}}},
                "owner": 41, "owner_start": "9001", "process": 42, "process_start": "9002",
            })
        );
        let mut earlier = json;
        earlier.as_object_mut().unwrap().remove("owner_start");
        let decoded: AppearancePreviewFile = serde_json::from_value(earlier).unwrap();
        assert_eq!(decoded.owner_start, None);
        assert_eq!(decoded.appearance.appearance, preview.appearance.appearance);
        assert!(serde_json::from_str::<AppearancePreviewFile>("not a preview").is_err());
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

        let stack =
            ShaderStack::try_new(vec![ShaderPath::try_new(shader().into()).unwrap()]).unwrap();
        let appearance = Appearance {
            main: WindowAppearance {
                font: Some(FontFamily::try_new("Fira Code".to_owned()).unwrap()),
                font_size: Some(FontSize::try_new(18).unwrap()),
                theme: Some(Theme::try_new("Dracula".to_owned()).unwrap()),
                padding: Some(Padding::try_new(16).unwrap()),
                opacity: Some(Opacity::try_new(80).unwrap()),
                shaders: Some(stack.clone()),
                animate: Some(CustomShaderAnimation::Disabled),
                shader_fps: Some(ShaderFrameRate::default()),
            },
            quake: WindowAppearance {
                font_size: Some(FontSize::try_new(11).unwrap()),
                shaders: Some(ShaderStack::default()),
                ..WindowAppearance::default()
            },
            ask: WindowAppearance::default(),
        };
        let action = Action::Preview {
            appearance: Box::new(appearance.clone()),
            owner: 7,
        };
        let json = serde_json::to_value(action).unwrap();
        assert_eq!(
            json,
            json!({
                "action": "preview",
                "appearance": {
                    "main": {
                        "font": "Fira Code",
                        "font_size": 18,
                        "theme": "Dracula",
                        "padding": 16,
                        "opacity": 80,
                        "shaders": [shader()],
                        "animate": false,
                        "shader_fps": "60",
                    },
                    "quake": {"font_size": 11, "shaders": []},
                },
                "owner": 7,
            })
        );
        let decoded: Action = serde_json::from_value(json).unwrap();
        assert!(matches!(
            decoded,
            Action::Preview { appearance: actual, owner: 7 } if *actual == appearance
        ));
    }

    #[test]
    fn settings_saved_before_per_window_appearance_apply_their_values_to_every_window() {
        let uniform = |shaders: Option<ShaderStack>, animate| {
            Appearance::uniform(WindowAppearance {
                font_size: Some(FontSize::try_new(11).unwrap()),
                shaders,
                animate,
                ..WindowAppearance::default()
            })
        };
        let stack =
            ShaderStack::try_new(vec![ShaderPath::try_new(shader().into()).unwrap()]).unwrap();
        let mut per_window_shaders = uniform(None, None);
        per_window_shaders.main.shaders = Some(stack.clone());
        per_window_shaders.quake.animate = Some(CustomShaderAnimation::Always);
        for (legacy, expected) in [
            (
                json!({"font_size": 11, "shaders": [shader()], "animate": false}),
                uniform(Some(stack.clone()), Some(CustomShaderAnimation::Disabled)),
            ),
            (
                json!({"font_size": 11, "shader": "off"}),
                uniform(Some(ShaderStack::default()), None),
            ),
            (
                json!({"font_size": 11, "shader": {"file": shader()}}),
                uniform(Some(stack.clone()), None),
            ),
            (
                json!({
                    "font_size": 11,
                    "shaders": [shader()],
                    "shader_settings": {
                        "main": {"shaders": [shader()]},
                        "quake": {"animate": "always"},
                    },
                }),
                per_window_shaders,
            ),
        ] {
            let decoded: SavedSettings =
                serde_json::from_value(json!({"appearance": legacy})).unwrap();
            assert_eq!(decoded.appearance, expected);
        }
    }

    #[test]
    fn appearance_decoding_rejects_invalid_values_in_settings_actions_and_state() {
        let optional = std::path::Path::new(shader()).with_file_name("glow.glsl");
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
                padding_points: 2,
                opacity_percent: 10,
                shaders: vec![
                    CustomShader {
                        path: ShaderPath::try_new(shader().into()).unwrap(),
                        optional: false,
                    },
                    CustomShader {
                        path: ShaderPath::try_new(optional.clone()).unwrap(),
                        optional: true,
                    },
                ],
                animate: CustomShaderAnimation::Focused,
                shader_fps: ShaderFrameRate::default(),
            },
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::NameAndTerminal,
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: Vec::new(),
        };
        let state_json = serde_json::to_value(&state).unwrap();
        assert_eq!(
            state_json["inherited"]["shaders"],
            json!([shader(), format!("?{}", optional.display())])
        );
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
            json!({"shader_settings": {"ask": {"shaders": ["relative.glsl"]}}}),
            json!({"shader_settings": {"quake": {"shader_fps": "fast"}}}),
            json!({"shader_settings": {"other": {}}}),
            json!({"quake": {"font_size": 5}}),
            json!({"ask": {"theme": "theme\ncommand = unsafe"}}),
            json!({"main": {"shaders": ["relative.glsl"]}}),
            json!({"main": {"shader_settings": {}}}),
            json!({"other": {}}),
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
        for (key, value) in [
            ("theme", json!("theme\ncommand = unsafe")),
            ("shaders", json!(["relative.glsl"])),
            ("shaders", json!(["?relative.glsl"])),
        ] {
            let mut state_json = state_json.clone();
            state_json["inherited"][key] = value;
            assert!(serde_json::from_value::<State>(state_json).is_err());
        }
    }

    #[test]
    fn tab_title_modes_travel_by_name_and_older_companions_still_decode() {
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
                padding_points: 2,
                opacity_percent: 100,
                shaders: Vec::new(),
                animate: CustomShaderAnimation::Focused,
                shader_fps: ShaderFrameRate::default(),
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
        let inherited = state_json["inherited"].as_object_mut().unwrap();
        let padding = inherited.remove("padding_points").unwrap();
        inherited.insert("padding_pixels".to_owned(), padding);
        inherited.remove("shaders");
        inherited.insert("shader_names".to_owned(), json!(["glow.glsl"]));
        let older: State = serde_json::from_value(state_json).unwrap();
        assert_eq!(older.tab_title_mode, TerminalTabTitleMode::Name);
        assert_eq!(older.inherited, state.inherited);
    }
}
