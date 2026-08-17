#![cfg(test)]

//! Drives command palette action endpoints through the real process and migrated `SQLite` database.

use std::{
    path::Path,
    process::{Child, Command},
};

use mimux_models::{
    CmdPaletteActionId, CmdPaletteActionText, CmdPaletteBuiltInAction, CmdPaletteIcon,
    CmdPaletteItemLabel, CmdPaletteKeypressKey, CmdPaletteKeypressModifier, CmdPaletteMenuDraftId,
};
use mimux_wire::{
    CmdPaletteActionDefinitionDto, CmdPaletteActionDto, CmdPaletteActionRequest,
    CmdPaletteActionsDto, CmdPaletteMenuDraftDto, CmdPaletteMenuDraftTargetDto,
    CmdPaletteMenuTargetDto, ProfileCmdPaletteDto, ReplaceProfileCmdPaletteRequest,
};

mod support;

fn spawn_server(port: u16, data_root: &Path, state_root: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_mimux-server"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .current_dir(data_root)
        .env("XDG_DATA_HOME", data_root)
        .env("XDG_STATE_HOME", state_root)
        .spawn()
        .expect("spawn mimux-server")
}

struct CmdPaletteApi {
    server: support::ServerProcess,
    client: reqwest::blocking::Client,
    data_root: tempfile::TempDir,
    state_root: tempfile::TempDir,
}

impl CmdPaletteApi {
    fn start() -> Self {
        let data_root = tempfile::tempdir().unwrap();
        let state_root = tempfile::tempdir().unwrap();
        let server = support::spawn_on_free_port(|port| {
            spawn_server(port, data_root.path(), state_root.path())
        });
        Self {
            server,
            client: reqwest::blocking::Client::new(),
            data_root,
            state_root,
        }
    }

    fn restart(mut self) -> Self {
        drop(self.server);
        self.server = support::spawn_on_free_port(|port| {
            spawn_server(port, self.data_root.path(), self.state_root.path())
        });
        self
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.server.port())
    }

    fn send(&self, method: reqwest::Method, path: &str) -> reqwest::blocking::Response {
        self.client.request(method, self.url(path)).send().unwrap()
    }

    fn send_json<Body: serde::Serialize + ?Sized>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &Body,
    ) -> reqwest::blocking::Response {
        self.client
            .request(method, self.url(path))
            .json(body)
            .send()
            .unwrap()
    }

    fn get_json<ResponseBody: serde::de::DeserializeOwned>(&self, path: &str) -> ResponseBody {
        self.send(reqwest::Method::GET, path)
            .error_for_status()
            .unwrap()
            .json()
            .unwrap()
    }

    fn create_profile(&self, name: &str) {
        let response = self.send_json(
            reqwest::Method::POST,
            "/profiles",
            &mimux_wire::CreateProfileRequest {
                profile_name: mimux_models::ProfileName::try_new(name).unwrap(),
            },
        );
        assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    }

    fn actions(&self) -> CmdPaletteActionsDto {
        self.get_json("/cmd-palette-actions")
    }

    fn post_action(&self, request: &CmdPaletteActionRequest) -> reqwest::blocking::Response {
        self.send_json(reqwest::Method::POST, "/cmd-palette-actions", request)
    }

    fn create_action(&self, request: &CmdPaletteActionRequest) -> CmdPaletteActionDto {
        let response = self.post_action(request);
        assert_eq!(response.status(), reqwest::StatusCode::CREATED);
        response.json().unwrap()
    }

    fn update_action(
        &self,
        cmd_palette_action_id: CmdPaletteActionId,
        request: &CmdPaletteActionRequest,
    ) -> reqwest::blocking::Response {
        self.send_json(
            reqwest::Method::PUT,
            &format!("/cmd-palette-actions/{cmd_palette_action_id}"),
            request,
        )
    }

    fn delete_action(
        &self,
        cmd_palette_action_id: CmdPaletteActionId,
    ) -> reqwest::blocking::Response {
        self.send(
            reqwest::Method::DELETE,
            &format!("/cmd-palette-actions/{cmd_palette_action_id}"),
        )
    }

    fn profile_cmd_palette(&self, profile_name: &str) -> ProfileCmdPaletteDto {
        self.get_json(&format!("/profiles/{profile_name}/cmd-palette"))
    }

    fn replace_profile_cmd_palette(
        &self,
        profile_name: &str,
        request: &ReplaceProfileCmdPaletteRequest,
    ) -> reqwest::blocking::Response {
        self.send_json(
            reqwest::Method::PUT,
            &format!("/profiles/{profile_name}/cmd-palette"),
            request,
        )
    }
}

fn label(value: &str) -> CmdPaletteItemLabel {
    CmdPaletteItemLabel::try_new(value).unwrap()
}

fn icon(value: &str) -> CmdPaletteIcon {
    CmdPaletteIcon::try_new(value).unwrap()
}

fn draft_id(value: u32) -> CmdPaletteMenuDraftId {
    CmdPaletteMenuDraftId::try_new(value).unwrap()
}

fn action_id(value: i64) -> CmdPaletteActionId {
    CmdPaletteActionId::try_new(value).unwrap()
}

fn draft_menu(
    id: u32,
    label_value: &str,
    icon_value: &str,
    entries: Vec<CmdPaletteMenuDraftTargetDto>,
) -> CmdPaletteMenuDraftDto {
    CmdPaletteMenuDraftDto {
        cmd_palette_menu_id: draft_id(id),
        label: label(label_value),
        icon: icon(icon_value),
        entries,
    }
}

fn menu_target(id: u32) -> CmdPaletteMenuDraftTargetDto {
    CmdPaletteMenuDraftTargetDto::Menu {
        cmd_palette_menu_id: draft_id(id),
    }
}

fn action_target(cmd_palette_action_id: CmdPaletteActionId) -> CmdPaletteMenuDraftTargetDto {
    CmdPaletteMenuDraftTargetDto::CmdPaletteAction {
        cmd_palette_action_id,
    }
}

fn built_in_target(built_in_action: CmdPaletteBuiltInAction) -> CmdPaletteMenuDraftTargetDto {
    CmdPaletteMenuDraftTargetDto::BuiltIn { built_in_action }
}

fn replacement(menus: Vec<CmdPaletteMenuDraftDto>) -> ReplaceProfileCmdPaletteRequest {
    ReplaceProfileCmdPaletteRequest {
        root_cmd_palette_menu_id: draft_id(1),
        menus,
    }
}

fn text_action(label_value: &str, text: &str) -> CmdPaletteActionRequest {
    CmdPaletteActionRequest {
        label: label(label_value),
        icon: icon("text-cursor-input"),
        definition: CmdPaletteActionDefinitionDto::Text {
            text: CmdPaletteActionText::try_new(text).unwrap(),
        },
    }
}

fn keypress_action(
    label_value: &str,
    key: &str,
    modifier: Option<CmdPaletteKeypressModifier>,
) -> CmdPaletteActionRequest {
    CmdPaletteActionRequest {
        label: label(label_value),
        icon: icon("keyboard"),
        definition: CmdPaletteActionDefinitionDto::Keypress {
            key: CmdPaletteKeypressKey::try_new(key).unwrap(),
            modifier,
        },
    }
}

fn shared_submenu_replacement(
    cmd_palette_action_id: CmdPaletteActionId,
) -> ReplaceProfileCmdPaletteRequest {
    replacement(vec![
        draft_menu(
            1,
            "Main",
            "circle-dot",
            vec![menu_target(2), menu_target(3)],
        ),
        draft_menu(2, "Files", "folder", vec![menu_target(4)]),
        draft_menu(3, "Terminal", "terminal", vec![menu_target(4)]),
        draft_menu(
            4,
            "Shared",
            "share-2",
            vec![
                action_target(cmd_palette_action_id),
                built_in_target(CmdPaletteBuiltInAction::OpenSettings),
            ],
        ),
    ])
}

fn single_action_replacement(
    cmd_palette_action_id: CmdPaletteActionId,
) -> ReplaceProfileCmdPaletteRequest {
    replacement(vec![draft_menu(
        1,
        "Main",
        "circle-dot",
        vec![action_target(cmd_palette_action_id)],
    )])
}

fn cyclic_replacement() -> ReplaceProfileCmdPaletteRequest {
    replacement(vec![
        draft_menu(1, "Main", "circle-dot", vec![menu_target(2)]),
        draft_menu(2, "Loop", "refresh-cw", vec![menu_target(1)]),
    ])
}

fn built_in_only_replacement() -> ReplaceProfileCmdPaletteRequest {
    replacement(vec![draft_menu(
        1,
        "Main",
        "circle-dot",
        vec![built_in_target(CmdPaletteBuiltInAction::OpenSettings)],
    )])
}

#[test]
fn reusable_actions_are_typed_crud_resources_and_survive_restart() {
    let api = CmdPaletteApi::start();

    let initial = api.actions();
    assert_eq!(initial.actions.len(), 5);
    assert!(initial.actions.iter().all(|action| matches!(
        action.definition,
        CmdPaletteActionDefinitionDto::Keypress { .. }
    )));

    let created = api.create_action(&text_action("Git status", "git status --short"));
    assert_eq!(created.label.as_ref(), "Git status");

    let invalid_keypress = api.post_action(&keypress_action(
        "Invalid",
        "enter",
        Some(CmdPaletteKeypressModifier::Alt),
    ));
    assert_eq!(invalid_keypress.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(
        invalid_keypress
            .json::<mimux_wire::CreateCmdPaletteActionApiError>()
            .unwrap(),
        mimux_wire::CreateCmdPaletteActionApiError::InvalidDefinition,
    );

    let built_in_payload = api
        .client
        .post(api.url("/cmd-palette-actions"))
        .header("content-type", "application/json")
        .body(
            r#"{"label":"Settings","icon":"settings","definition":{"kind":"built_in","command":"open_settings"}}"#,
        )
        .send()
        .unwrap();
    assert_eq!(
        built_in_payload.status(),
        reqwest::StatusCode::UNPROCESSABLE_ENTITY
    );

    let duplicate = api.post_action(&text_action("Git status", "pwd"));
    assert_eq!(duplicate.status(), reqwest::StatusCode::CONFLICT);

    let updated_request = keypress_action("Close pane", "w", Some(CmdPaletteKeypressModifier::Alt));
    let updated = api.update_action(created.cmd_palette_action_id, &updated_request);
    assert_eq!(updated.status(), reqwest::StatusCode::OK);
    assert_eq!(
        updated.json::<CmdPaletteActionDto>().unwrap().label,
        label("Close pane")
    );

    let api = api.restart();
    let persisted = api
        .actions()
        .actions
        .into_iter()
        .find(|action| action.cmd_palette_action_id == created.cmd_palette_action_id)
        .unwrap();
    assert_eq!(persisted.label, label("Close pane"));
    assert_eq!(persisted.definition, updated_request.definition);

    let deleted = api.delete_action(created.cmd_palette_action_id);
    assert_eq!(deleted.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(
        api.actions()
            .actions
            .iter()
            .all(|action| action.cmd_palette_action_id != created.cmd_palette_action_id)
    );
}

#[test]
fn profile_menus_are_independent_dags_with_atomic_action_references() {
    let api = CmdPaletteApi::start();
    api.create_profile("work");
    api.create_profile("personal");

    let work_default = api.profile_cmd_palette("work");
    let personal_default = api.profile_cmd_palette("personal");
    assert_ne!(
        work_default.root_cmd_palette_menu_id,
        personal_default.root_cmd_palette_menu_id
    );
    assert_eq!(work_default.menus.len(), 1);
    assert_eq!(
        work_default.menus[0].entries,
        CmdPaletteBuiltInAction::PROFILE_DEFAULTS
            .into_iter()
            .map(|built_in_action| CmdPaletteMenuTargetDto::BuiltIn { built_in_action })
            .collect::<Vec<_>>()
    );

    let custom = api.create_action(&text_action("List files", "ls -la"));
    let replacement = shared_submenu_replacement(custom.cmd_palette_action_id);
    let replaced = api.replace_profile_cmd_palette("work", &replacement);
    assert_eq!(replaced.status(), reqwest::StatusCode::OK);
    let replaced: ProfileCmdPaletteDto = replaced.json().unwrap();
    assert_eq!(api.profile_cmd_palette("work"), replaced);
    assert_eq!(api.profile_cmd_palette("personal"), personal_default);

    let in_use = api.delete_action(custom.cmd_palette_action_id);
    assert_eq!(in_use.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(
        in_use
            .json::<mimux_wire::DeleteCmdPaletteActionApiError>()
            .unwrap(),
        mimux_wire::DeleteCmdPaletteActionApiError::InUse {
            cmd_palette_action_id: custom.cmd_palette_action_id,
        }
    );

    let unknown_action = single_action_replacement(action_id(i64::MAX));
    let missing = api.replace_profile_cmd_palette("work", &unknown_action);
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);
    assert_eq!(api.profile_cmd_palette("work"), replaced);

    let cycle = cyclic_replacement();
    let invalid = api.replace_profile_cmd_palette("work", &cycle);
    assert_eq!(invalid.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(api.profile_cmd_palette("work"), replaced);

    let built_in_only = built_in_only_replacement();
    assert_eq!(
        api.replace_profile_cmd_palette("work", &built_in_only)
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        api.delete_action(custom.cmd_palette_action_id).status(),
        reqwest::StatusCode::NO_CONTENT
    );
}
