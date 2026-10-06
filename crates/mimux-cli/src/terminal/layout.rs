use clap::{Args, Subcommand};
use mimux_client::request;
use mimux_models::{
    connections::ConfiguredServerPort,
    terminal_layout::{
        TerminalLayout, TerminalLayoutChanges, TerminalLayoutConfiguration, TerminalLayoutId,
    },
};
use mimux_wire::pb;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    error::Error,
    json::{DecodeJson, Field, Json},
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
    /// Add a layout selecting a menu, keybar, and controls arrangement.
    #[command(after_long_help = r##"Example:
  mimux terminal layout add '{"title":"Work","icon":"terminal","color":"#f47700","cmd_palette_menu_id":1,"terminal_keybar_id":1,"terminal_controls_id":1}'"##)]
    Add {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::TerminalLayoutConfiguration>,
    },
    /// List layouts, marking the user default.
    List,
    /// Get a layout and its default state as JSON.
    Get { id: TerminalLayoutId },
    /// Change selected layout configuration fields; omitted fields retain their value.
    Edit {
        id: TerminalLayoutId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::TerminalLayoutChanges>,
    },
    /// Delete a layout; the user default cannot be deleted.
    Delete { id: TerminalLayoutId },
    /// Select the default layout inherited by projects and profiles.
    Default { id: TerminalLayoutId },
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
                .create_terminal_layout(request(pb::CreateTerminalLayoutRequest {
                    configuration: Some(payload.0),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .terminal_layout_id;
            return Outcome::mutation("Added terminal layout", id, arguments.json);
        }
        Command::List | Command::Get { .. } => {
            let response = client
                .terminal_actions()
                .get_terminal_layouts(request(pb::GetTerminalLayoutsRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner();
            let records = response
                .layouts
                .into_iter()
                .map(|layout| layout_json(layout, response.default_terminal_layout_id))
                .collect::<Result<Vec<_>, _>>()?;
            if let Command::Get { id } = arguments.command {
                let record = records
                    .into_iter()
                    .find(|record| record["id"] == id.into_inner())
                    .ok_or_else(|| {
                        Error::NotFound(format!("terminal layout {id} was not found"))
                    })?;
                return Outcome::json(ExitCode::Success, &record);
            }
            return Outcome::collection(&records, arguments.json, |record| {
                format!(
                    "{} :: {}{}",
                    record["id"],
                    record["configuration"]["title"]
                        .as_str()
                        .unwrap_or_default(),
                    if record["default"] == true {
                        " (default)"
                    } else {
                        ""
                    }
                )
            });
        }
        Command::Edit { id, payload } => {
            client
                .terminal_actions()
                .update_terminal_layout(request(pb::UpdateTerminalLayoutRequest {
                    terminal_layout_id: id.into_inner(),
                    changes: Some(payload.0),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Delete { id } => {
            client
                .terminal_actions()
                .delete_terminal_layout(request(pb::DeleteTerminalLayoutRequest {
                    terminal_layout_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            return Outcome::mutation("Deleted terminal layout", id.into_inner(), arguments.json);
        }
        Command::Default { id } => {
            client
                .terminal_actions()
                .set_default_terminal_layout(request(pb::SetDefaultTerminalLayoutRequest {
                    terminal_layout_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
    };
    Outcome::mutation("Updated terminal layout", id.into_inner(), arguments.json)
}

fn layout_json(layout: pb::TerminalLayout, default_id: i64) -> Result<Value, Error> {
    let layout =
        TerminalLayout::try_from(layout).map_err(|error| Error::Unexpected(error.to_string()))?;
    let configuration = layout.configuration();
    Ok(
        json!({"id": *layout.id().as_ref(), "default": *layout.id().as_ref() == default_id,
        "configuration": {"title": configuration.title().to_string(), "icon": configuration.icon().to_string(),
            "color": configuration.color().to_string(), "cmd_palette_menu_id": *configuration.menu_id().as_ref(),
            "terminal_keybar_id": *configuration.keybar_id().as_ref(), "terminal_controls_id": *configuration.controls_id().as_ref()}}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigurationJson {
    title: String,
    icon: String,
    color: String,
    cmd_palette_menu_id: i64,
    terminal_keybar_id: i64,
    terminal_controls_id: i64,
}

impl DecodeJson for pb::TerminalLayoutConfiguration {
    type Input = ConfigurationJson;
    fn decode(input: ConfigurationJson) -> Result<Self, String> {
        let configuration = TerminalLayoutConfiguration::try_from(Self {
            title: input.title,
            icon: input.icon,
            color: input.color,
            cmd_palette_menu_id: input.cmd_palette_menu_id,
            terminal_keybar_id: input.terminal_keybar_id,
            terminal_controls_id: input.terminal_controls_id,
        })
        .map_err(|error| error.to_string())?;
        Ok((&configuration).into())
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ChangesJson {
    title: Field<String>,
    icon: Field<String>,
    color: Field<String>,
    cmd_palette_menu_id: Field<i64>,
    terminal_keybar_id: Field<i64>,
    terminal_controls_id: Field<i64>,
}

impl DecodeJson for pb::TerminalLayoutChanges {
    type Input = ChangesJson;
    fn decode(input: ChangesJson) -> Result<Self, String> {
        let value = Self {
            title: input.title.set("title")?,
            icon: input.icon.set("icon")?,
            color: input.color.set("color")?,
            cmd_palette_menu_id: input.cmd_palette_menu_id.set("cmd_palette_menu_id")?,
            terminal_keybar_id: input.terminal_keybar_id.set("terminal_keybar_id")?,
            terminal_controls_id: input.terminal_controls_id.set("terminal_controls_id")?,
        };
        if value == Self::default() {
            return Err("layout edit requires at least one changed field".into());
        }
        let changes = TerminalLayoutChanges::try_from(value).map_err(|error| error.to_string())?;
        Ok((&changes).into())
    }
}
