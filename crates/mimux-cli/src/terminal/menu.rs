use clap::{Args, Subcommand};
use mimux_client::request;
use mimux_models::{
    CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuPlacementOption, CmdPaletteMenuTarget,
    connections::ConfiguredServerPort,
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
    /// Add a complete menu graph; menu IDs in the payload are graph-local identities.
    #[command(after_long_help = r#"Example:
  mimux terminal menu add '{"root_menu_id":1,"menus":[{"id":1,"label":"Work","icon":"terminal","entries":[{"action_id":1}]}]}'"#)]
    Add {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::CommandPaletteMenuGraph>,
    },
    /// List selectable root menu IDs and labels.
    List,
    /// Get the complete graph as JSON.
    Get { id: CmdPaletteMenuId },
    /// Replace the graph from `root_menu_id` and menus.
    Edit {
        id: CmdPaletteMenuId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::CommandPaletteMenuGraph>,
    },
    /// Delete a graph that is not selected by a layout.
    Delete { id: CmdPaletteMenuId },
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
                .create_command_palette_menu_graph(request(
                    pb::CreateCommandPaletteMenuGraphRequest {
                        graph: Some(payload.0),
                    },
                ))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .cmd_palette_menu_id;
            return Outcome::mutation("Added command palette menu", id, arguments.json);
        }
        Command::List => {
            let records = client
                .terminal_actions()
                .list_command_palette_root_menus(request(pb::ListCommandPaletteRootMenusRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .menus
                .into_iter()
                .map(menu_option_json)
                .collect::<Result<Vec<_>, _>>()?;
            return Outcome::collection(&records, arguments.json, |record| {
                format!(
                    "{} :: {}",
                    record["id"],
                    record["label"].as_str().unwrap_or_default()
                )
            });
        }
        Command::Get { id } => {
            let graph = client
                .terminal_actions()
                .get_command_palette_menu_graph(request(pb::GetCommandPaletteMenuGraphRequest {
                    cmd_palette_menu_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .command_palette
                .ok_or_else(|| {
                    Error::Unexpected("Mimux omitted the command palette graph".into())
                })?;
            let graph = CmdPaletteMenuGraph::try_from(graph)
                .map_err(|error| Error::Unexpected(error.to_string()))?;
            return Outcome::json(ExitCode::Success, &graph_json(id, &graph));
        }
        Command::Edit { id, payload } => {
            client
                .terminal_actions()
                .replace_command_palette_menu_graph(request(
                    pb::ReplaceCommandPaletteMenuGraphRequest {
                        cmd_palette_menu_id: id.into_inner(),
                        root_command_palette_menu_id: payload.0.root_command_palette_menu_id,
                        menus: payload.0.menus,
                    },
                ))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Delete { id } => {
            client
                .terminal_actions()
                .delete_command_palette_menu_graph(request(
                    pb::DeleteCommandPaletteMenuGraphRequest {
                        cmd_palette_menu_id: id.into_inner(),
                    },
                ))
                .await
                .map_err(|status| rpc::error(&status))?;
            return Outcome::mutation(
                "Deleted command palette menu",
                id.into_inner(),
                arguments.json,
            );
        }
    };
    Outcome::mutation(
        "Updated command palette menu",
        id.into_inner(),
        arguments.json,
    )
}

fn graph_json(id: CmdPaletteMenuId, graph: &CmdPaletteMenuGraph) -> Value {
    json!({"id": id.into_inner(), "root_menu_id": *graph.root_menu_id().as_ref(),
        "menus": graph.menus().iter().map(|menu| json!({"id": *menu.id().as_ref(), "label": menu.label().to_string(), "icon": menu.icon().to_string(),
            "entries": menu.entries().iter().map(|entry| match entry {
                CmdPaletteMenuTarget::Action(id) => json!({"action_id": *id.as_ref()}),
                CmdPaletteMenuTarget::Menu(id) => json!({"menu_id": *id.as_ref()}),
            }).collect::<Vec<_>>()})).collect::<Vec<_>>()})
}

fn menu_option_json(menu: pb::CommandPaletteMenuPlacementOption) -> Result<Value, Error> {
    let menu = CmdPaletteMenuPlacementOption::try_from(menu)
        .map_err(|error| Error::Unexpected(error.to_string()))?;
    Ok(json!({
        "id": *menu.menu_id().as_ref(),
        "label": menu.label().to_string(),
        "root": menu.root(),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GraphJson {
    root_menu_id: i64,
    menus: Vec<MenuJson>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MenuJson {
    id: i64,
    label: String,
    icon: String,
    entries: Vec<EntryJson>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EntryJson {
    Action(ActionJson),
    Menu(MenuTargetJson),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionJson {
    action_id: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MenuTargetJson {
    menu_id: i64,
}

impl DecodeJson for pb::CommandPaletteMenuGraph {
    type Input = GraphJson;
    fn decode(input: GraphJson) -> Result<Self, String> {
        let graph = Self {
            root_command_palette_menu_id: input.root_menu_id,
            menus: input
                .menus
                .into_iter()
                .map(|menu| pb::CommandPaletteMenu {
                    command_palette_menu_id: menu.id,
                    label: menu.label,
                    icon: menu.icon,
                    entries: menu
                        .entries
                        .into_iter()
                        .map(|entry| pb::CommandPaletteMenuTarget {
                            value: Some(match entry {
                                EntryJson::Action(action) => {
                                    pb::command_palette_menu_target::Value::TerminalActionId(
                                        action.action_id,
                                    )
                                }
                                EntryJson::Menu(menu) => {
                                    pb::command_palette_menu_target::Value::CommandPaletteMenuId(
                                        menu.menu_id,
                                    )
                                }
                            }),
                        })
                        .collect(),
                })
                .collect(),
        };
        let graph = CmdPaletteMenuGraph::try_from(graph).map_err(|error| error.to_string())?;
        Ok((&graph).into())
    }
}
