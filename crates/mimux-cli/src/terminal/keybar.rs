use clap::{Args, Subcommand};
use mimux_client::request;
use mimux_models::{
    connections::ConfiguredServerPort,
    terminal_keybar::{
        TerminalKeybar, TerminalKeybarConfiguration, TerminalKeybarId, TerminalKeybarTitle,
    },
};
use mimux_wire::pb;
use serde::Deserialize;
use serde_json::json;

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
    /// Add a keybar from {"title":"Work","actions":[1,2]}.
    Add {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::CreateTerminalKeybarRequest>,
    },
    /// List keybar IDs and titles.
    List,
    /// Get ordered action IDs as JSON.
    Get { id: TerminalKeybarId },
    /// Replace ordered actions and optionally change title.
    Edit {
        id: TerminalKeybarId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::ReplaceTerminalKeybarRequest>,
    },
    /// Delete a keybar that is not selected by a layout.
    Delete { id: TerminalKeybarId },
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
                .create_terminal_keybar(request(payload.0))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .terminal_keybar_id;
            return Outcome::mutation("Added terminal keybar", id, arguments.json);
        }
        Command::List => {
            let records = client
                .terminal_actions()
                .list_terminal_keybars(request(pb::ListTerminalKeybarsRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .keybars
                .into_iter()
                .map(|keybar| {
                    let keybar = TerminalKeybar::try_from(keybar)
                        .map_err(|error| Error::Unexpected(error.to_string()))?;
                    Ok(json!({"id": *keybar.id().as_ref(), "title": keybar.title().to_string()}))
                })
                .collect::<Result<Vec<_>, Error>>()?;
            return Outcome::collection(&records, arguments.json, |record| {
                format!(
                    "{} :: {}",
                    record["id"],
                    record["title"].as_str().unwrap_or_default()
                )
            });
        }
        Command::Get { id } => {
            let keybar = client
                .terminal_actions()
                .get_terminal_keybar(request(pb::GetTerminalKeybarRequest {
                    terminal_keybar_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .keybar
                .ok_or_else(|| {
                    Error::Unexpected("Mimux omitted terminal keybar configuration".into())
                })?;
            let configuration = TerminalKeybarConfiguration::try_from(keybar)
                .map_err(|error| Error::Unexpected(error.to_string()))?;
            return Outcome::json(
                ExitCode::Success,
                &json!({"id": id.into_inner(), "actions": configuration.placements().iter().map(|id| *id.as_ref()).collect::<Vec<_>>()}),
            );
        }
        Command::Edit { id, payload } => {
            let mut value = payload.0;
            value.terminal_keybar_id = id.into_inner();
            client
                .terminal_actions()
                .replace_terminal_keybar(request(value))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Delete { id } => {
            client
                .terminal_actions()
                .delete_terminal_keybar(request(pb::DeleteTerminalKeybarRequest {
                    terminal_keybar_id: id.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            return Outcome::mutation("Deleted terminal keybar", id.into_inner(), arguments.json);
        }
    };
    Outcome::mutation("Updated terminal keybar", id.into_inner(), arguments.json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddJson {
    title: String,
    actions: Vec<i64>,
}

fn actions(values: Vec<i64>) -> Result<Vec<i64>, String> {
    let configuration =
        TerminalKeybarConfiguration::try_from(pb::TerminalKeybarConfiguration { actions: values })
            .map_err(|error| error.to_string())?;
    Ok(pb::TerminalKeybarConfiguration::from(&configuration).actions)
}

impl DecodeJson for pb::CreateTerminalKeybarRequest {
    type Input = AddJson;
    fn decode(input: AddJson) -> Result<Self, String> {
        let title = TerminalKeybarTitle::try_new(input.title).map_err(|error| error.to_string())?;
        Ok(Self {
            title: title.to_string(),
            actions: actions(input.actions)?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditJson {
    #[serde(default)]
    title: Field<String>,
    actions: Vec<i64>,
}

impl DecodeJson for pb::ReplaceTerminalKeybarRequest {
    type Input = EditJson;
    fn decode(input: EditJson) -> Result<Self, String> {
        let title = input
            .title
            .set("title")?
            .map(TerminalKeybarTitle::try_new)
            .transpose()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            terminal_keybar_id: 0,
            title: title.map(|title| title.to_string()),
            actions: actions(input.actions)?,
        })
    }
}
