use clap::{Args, Subcommand};
use mimux_client::request;
use mimux_models::{
    TerminalActionAppearance, TerminalActionCatalog, TerminalActionConfiguration,
    TerminalActionDefinition, TerminalActionId, TerminalActionPlacement, TerminalActionPlacements,
    TerminalBuiltInAction, TerminalKeyCombinationModifier, connections::ConfiguredServerPort,
};
use mimux_wire::pb;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    error::Error,
    json::{DecodeJson, Json},
    output::{ExitCode, Outcome},
    rpc,
};

#[derive(Debug, Args)]
pub(super) struct Arguments {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Add an action from its configuration.
    #[command(after_long_help = r#"Example:
  mimux terminal action add '{"definition":{"kind":"text","text":"ls","submit":true}}'

Custom definitions: text (text, submit) or key_combination (key, modifier).
Existing built-in actions can be edited using their configuration from get.
Appearance is optional; an explicit appearance takes icon, optional label, and optional color."#)]
    Add {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::CreateTerminalActionRequest>,
    },
    /// List actions, including built-in actions.
    List,
    /// Get a complete action configuration as JSON.
    Get { id: TerminalActionId },
    /// Change an action, supplying `configuration` and `configuration_observed`.
    Edit {
        id: TerminalActionId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::UpdateTerminalActionRequest>,
    },
    /// Delete a custom action; an action still in use cannot be deleted.
    Delete { id: TerminalActionId },
    /// Get the action's placements and available menus and keybars as JSON.
    Placements { id: TerminalActionId },
    /// Replace placements with `command_palette_menu_ids` and `terminal_keybar_ids` arrays.
    Place {
        id: TerminalActionId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::TerminalActionPlacement>,
    },
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let client = crate::rpc::connect(port).await?;
    let id = match arguments.command {
        Command::Add { payload } => {
            let id = client
                .terminal_actions()
                .create_terminal_action(request(payload.0))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .terminal_action_id;
            return Outcome::mutation("Added terminal action", id, arguments.json);
        }
        Command::List | Command::Get { .. } => {
            let response = client
                .terminal_actions()
                .list_terminal_actions(request(pb::ListTerminalActionsRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner();
            let records = catalog_json(
                &TerminalActionCatalog::try_from(response)
                    .map_err(|error| Error::Unexpected(error.to_string()))?,
            );
            if let Command::Get { id } = arguments.command {
                let record = records
                    .into_iter()
                    .find(|record| record["id"] == id.into_inner())
                    .ok_or_else(|| {
                        Error::NotFound(format!("terminal action {id} was not found"))
                    })?;
                return Outcome::json(ExitCode::Success, &record);
            }
            return Outcome::collection(&records, arguments.json, |record| {
                format!(
                    "{} :: {}",
                    record["id"],
                    record["configuration"]["definition"]["kind"]
                        .as_str()
                        .unwrap_or_default()
                )
            });
        }
        Command::Edit { id, payload } => {
            let mut value = payload.0;
            value.terminal_action_id = id.into_inner();
            client
                .terminal_actions()
                .update_terminal_action(request(value))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Delete { id } => {
            client
                .terminal_actions()
                .delete_terminal_action(request(pb::DeleteTerminalActionRequest {
                    terminal_action_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            return Outcome::mutation("Deleted terminal action", id.into_inner(), arguments.json);
        }
        Command::Placements { id } => {
            let placements = client
                .terminal_actions()
                .get_terminal_action_placements(request(pb::GetTerminalActionPlacementsRequest {
                    terminal_action_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .placements
                .ok_or_else(|| {
                    Error::Unexpected("Mimux omitted terminal action placements".into())
                })?;
            let placements = TerminalActionPlacements::try_from(placements)
                .map_err(|error| Error::Unexpected(error.to_string()))?;
            return Outcome::json(ExitCode::Success, &placements_json(id, &placements));
        }
        Command::Place { id, payload } => {
            client
                .terminal_actions()
                .replace_terminal_action_placements(request(
                    pb::ReplaceTerminalActionPlacementsRequest {
                        terminal_action_id: id.into_inner(),
                        placement: Some(payload.0),
                    },
                ))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
    };
    Outcome::mutation("Updated terminal action", id.into_inner(), arguments.json)
}

/// Lists an action whose kind this build does not know with the definition kind `unsupported`.
fn catalog_json(catalog: &TerminalActionCatalog) -> Vec<Value> {
    let supported = catalog.supported().iter().map(|action| {
        json!({"id": *action.id().as_ref(), "configuration": configuration_json(action.configuration())})
    });
    let unsupported = catalog.unsupported().iter().map(|action| {
        json!({"id": *action.id().as_ref(), "configuration": {"appearance": action.appearance().map(appearance_json), "definition": {"kind": "unsupported"}}})
    });
    supported.chain(unsupported).collect()
}

fn appearance_json(appearance: &TerminalActionAppearance) -> Value {
    json!({"label": appearance.label().map(ToString::to_string), "icon": appearance.icon().to_string(), "color": appearance.color().map(|color| color.to_string())})
}

fn placements_json(id: TerminalActionId, placements: &TerminalActionPlacements) -> Value {
    json!({"id": id.into_inner(),
    "placement": {"command_palette_menu_ids": placements.placement().command_palette_menu_ids().iter().map(|id| *id.as_ref()).collect::<Vec<_>>(), "terminal_keybar_ids": placements.placement().keybar_ids().iter().map(|id| *id.as_ref()).collect::<Vec<_>>()},
    "command_palette_menus": placements.menu_options().iter().map(|menu| json!({"id": *menu.menu_id().as_ref(), "label": menu.label().to_string(), "root": menu.root()})).collect::<Vec<_>>(),
    "keybars": placements.keybar_options().iter().map(|keybar| json!({"id": *keybar.id().as_ref(), "title": keybar.title().to_string()})).collect::<Vec<_>>()})
}

fn configuration_json(configuration: &TerminalActionConfiguration) -> Value {
    let definition = match configuration.definition() {
        TerminalActionDefinition::Text(action) => {
            json!({"kind": "text", "text": action.text().to_string(), "submit": action.submit()})
        }
        TerminalActionDefinition::KeyCombination(combination) => {
            json!({"kind": "key_combination", "key": combination.key().to_string(), "modifier": combination.modifier().map(TerminalKeyCombinationModifier::as_str)})
        }
        TerminalActionDefinition::BuiltIn(action) => {
            json!({"kind": "built_in", "action": action.as_str()})
        }
    };
    json!({"appearance": configuration.appearance().map(appearance_json), "definition": definition})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigurationJson {
    appearance: Option<AppearanceJson>,
    definition: DefinitionJson,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppearanceJson {
    label: Option<String>,
    icon: String,
    color: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum DefinitionJson {
    Text {
        text: String,
        #[serde(default)]
        submit: bool,
    },
    KeyCombination {
        key: String,
        modifier: Option<String>,
    },
    BuiltIn {
        action: String,
    },
}

impl ConfigurationJson {
    fn decode(self) -> Result<pb::TerminalActionConfiguration, String> {
        let value = match self.definition {
            DefinitionJson::Text { text, submit } => {
                pb::terminal_action_definition::Value::Text(pb::TerminalTextAction { text, submit })
            }
            DefinitionJson::KeyCombination { key, modifier } => {
                let modifier = modifier
                    .map(|modifier| {
                        let modifier = modifier
                            .parse::<TerminalKeyCombinationModifier>()
                            .map_err(|error| error.to_string())?;
                        Ok::<_, String>(i32::from(pb::TerminalKeyCombinationModifier::from(
                            modifier,
                        )))
                    })
                    .transpose()?;
                pb::terminal_action_definition::Value::KeyCombination(pb::TerminalKeyCombination {
                    key,
                    modifier,
                })
            }
            DefinitionJson::BuiltIn { action } => {
                let action = action
                    .parse::<TerminalBuiltInAction>()
                    .map_err(|error| error.to_string())?;
                pb::terminal_action_definition::Value::BuiltIn(i32::from(
                    pb::TerminalBuiltInAction::from(action),
                ))
            }
        };
        let configuration =
            TerminalActionConfiguration::try_from(pb::TerminalActionConfiguration {
                appearance: self
                    .appearance
                    .map(|appearance| pb::TerminalActionAppearance {
                        label: appearance.label,
                        icon: appearance.icon,
                        color: appearance.color,
                    }),
                definition: Some(pb::TerminalActionDefinition { value: Some(value) }),
            })
            .map_err(|error| error.to_string())?;
        Ok((&configuration).into())
    }
}

impl DecodeJson for pb::CreateTerminalActionRequest {
    type Input = ConfigurationJson;
    fn decode(input: ConfigurationJson) -> Result<Self, String> {
        let configuration = input.decode()?;
        if matches!(
            configuration
                .definition
                .as_ref()
                .and_then(|definition| definition.value.as_ref()),
            Some(pb::terminal_action_definition::Value::BuiltIn(_))
        ) {
            return Err(
                "built-in actions are supplied by the application; edit an existing action".into(),
            );
        }
        Ok(Self {
            configuration: Some(configuration),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateJson {
    configuration: ConfigurationJson,
    configuration_observed: ConfigurationJson,
}

impl DecodeJson for pb::UpdateTerminalActionRequest {
    type Input = UpdateJson;
    fn decode(input: UpdateJson) -> Result<Self, String> {
        Ok(Self {
            terminal_action_id: 0,
            configuration: Some(input.configuration.decode()?),
            configuration_observed: Some(input.configuration_observed.decode()?),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlacementJson {
    command_palette_menu_ids: Vec<i64>,
    terminal_keybar_ids: Vec<i64>,
}

impl DecodeJson for pb::TerminalActionPlacement {
    type Input = PlacementJson;
    fn decode(input: PlacementJson) -> Result<Self, String> {
        let placement = TerminalActionPlacement::try_from(Self {
            command_palette_menu_ids: input.command_palette_menu_ids,
            terminal_keybar_ids: input.terminal_keybar_ids,
        })
        .map_err(|error| error.to_string())?;
        Ok((&placement).into())
    }
}
