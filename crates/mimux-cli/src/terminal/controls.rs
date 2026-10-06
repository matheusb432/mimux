use clap::{Args, Subcommand};
use mimux_client::request;
use mimux_models::{
    TerminalActionId,
    connections::ConfiguredServerPort,
    terminal_controls::{
        TerminalControlAppearance, TerminalControlAppearanceRevision,
        TerminalControlOpacityBehavior, TerminalControlTarget, TerminalControlVariant,
        TerminalControlVariants, TerminalControlWidget, TerminalControls, TerminalControlsChanges,
        TerminalControlsId, TerminalControlsRevision, TerminalControlsTitle,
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
    /// Add an arrangement from title and variants (`keyboard_hidden` and `keyboard_shown`).
    Add {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::CreateTerminalControlsRequest>,
    },
    /// List control arrangements with their revisions.
    List,
    /// Get a complete control arrangement and its revision as JSON.
    Get { id: TerminalControlsId },
    /// Change title or variants with `expected_revision` and changes.
    Edit {
        id: TerminalControlsId,
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::UpdateTerminalControlsRequest>,
    },
    /// Delete an unused arrangement with its observed revision.
    Delete {
        id: TerminalControlsId,
        #[arg(long)]
        expected_revision: TerminalControlsRevision,
    },
    /// List widget and action opacity settings and their revisions as JSON.
    Appearances,
    /// Change opacity for a widget or action with its observed revision.
    #[command(after_long_help = r#"Example:
  mimux terminal controls appearance '{"target":{"widget":"command_menu"},"expected_revision":1,"opacity_behavior":"translucent"}'

An action target uses {"action_id":1}. Opacity: opaque, translucent_until_interaction, translucent."#)]
    Appearance {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::UpdateTerminalControlAppearanceRequest>,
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
                .create_terminal_controls(request(payload.0))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .terminal_controls_id;
            return Outcome::mutation("Added terminal controls", id, arguments.json);
        }
        Command::List | Command::Get { .. } => {
            let records = client
                .terminal_actions()
                .list_terminal_controls(request(pb::ListTerminalControlsRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .controls
                .into_iter()
                .map(controls_json)
                .collect::<Result<Vec<_>, _>>()?;
            if let Command::Get { id } = arguments.command {
                let record = records
                    .into_iter()
                    .find(|record| record["id"] == id.into_inner())
                    .ok_or_else(|| {
                        Error::NotFound(format!("terminal controls {id} were not found"))
                    })?;
                return Outcome::json(ExitCode::Success, &record);
            }
            return Outcome::collection(&records, arguments.json, |record| {
                format!(
                    "{} :: {} (revision {})",
                    record["id"],
                    record["title"].as_str().unwrap_or_default(),
                    record["revision"]
                )
            });
        }
        Command::Edit { id, payload } => {
            let mut value = payload.0;
            value.terminal_controls_id = id.into_inner();
            client
                .terminal_actions()
                .update_terminal_controls(request(value))
                .await
                .map_err(|status| rpc::error(&status))?;
            id
        }
        Command::Delete {
            id,
            expected_revision,
        } => {
            client
                .terminal_actions()
                .delete_terminal_controls(request(pb::DeleteTerminalControlsRequest {
                    terminal_controls_id: id.into_inner(),
                    expected_revision: expected_revision.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            return Outcome::mutation("Deleted terminal controls", id.into_inner(), arguments.json);
        }
        Command::Appearances => {
            let records = client
                .terminal_actions()
                .list_terminal_control_appearances(request(
                    pb::ListTerminalControlAppearancesRequest {},
                ))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .appearances
                .into_iter()
                .map(appearance_json)
                .collect::<Result<Vec<_>, _>>()?;
            return Outcome::json(ExitCode::Success, &records);
        }
        Command::Appearance { payload } => {
            client
                .terminal_actions()
                .update_terminal_control_appearance(request(payload.0))
                .await
                .map_err(|status| rpc::error(&status))?;
            return if arguments.json {
                Outcome::json(ExitCode::Success, &json!({"updated": true}))
            } else {
                Ok(Outcome::success("Updated terminal control appearance"))
            };
        }
    };
    Outcome::mutation("Updated terminal controls", id.into_inner(), arguments.json)
}

fn controls_json(controls: pb::TerminalControls) -> Result<Value, Error> {
    let controls = TerminalControls::try_from(controls)
        .map_err(|error| Error::Unexpected(error.to_string()))?;
    Ok(
        json!({"id": *controls.id().as_ref(), "title": controls.title().to_string(), "revision": *controls.revision().as_ref(),
        "variants": {"keyboard_hidden": variant_json(controls.variants().variant(false)), "keyboard_shown": variant_json(controls.variants().variant(true))}}),
    )
}

fn appearance_json(appearance: pb::TerminalControlAppearance) -> Result<Value, Error> {
    let appearance = TerminalControlAppearance::try_from(appearance)
        .map_err(|error| Error::Unexpected(error.to_string()))?;
    Ok(json!({
        "target": target_json(appearance.target()),
        "opacity_behavior": appearance.opacity_behavior().id(),
        "revision": *appearance.revision().as_ref(),
    }))
}

fn variant_json(variant: &TerminalControlVariant) -> Value {
    json!({"viewport": {"width": variant.viewport().width(), "height": variant.viewport().height()},
        "screen": {"width": variant.screen().width(), "height": variant.screen().height()},
        "placements": variant.placements().iter().map(|placement| json!({"target": target_json(placement.target()), "x": placement.point().x(), "y": placement.point().y()})).collect::<Vec<_>>()})
}

fn target_json(target: TerminalControlTarget) -> Value {
    match target {
        TerminalControlTarget::Widget(widget) => json!({"widget": widget.id()}),
        TerminalControlTarget::Action(id) => json!({"action_id": *id.as_ref()}),
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TargetJson {
    Widget(WidgetJson),
    Action(ActionJson),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WidgetJson {
    widget: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionJson {
    action_id: i64,
}

impl TargetJson {
    fn decode(self) -> Result<TerminalControlTarget, String> {
        match self {
            Self::Widget(widget) => TerminalControlWidget::try_from(widget.widget.as_str())
                .map(TerminalControlTarget::Widget)
                .map_err(|error| error.to_string()),
            Self::Action(action) => TerminalActionId::try_new(action.action_id)
                .map(TerminalControlTarget::Action)
                .map_err(|error| error.to_string()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameJson {
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacementJson {
    target: TargetJson,
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VariantJson {
    viewport: FrameJson,
    screen: FrameJson,
    placements: Vec<PlacementJson>,
}

impl VariantJson {
    fn decode(self) -> Result<pb::TerminalControlVariant, String> {
        let placements = self
            .placements
            .into_iter()
            .map(|placement| {
                let target = match placement.target.decode()? {
                    TerminalControlTarget::Widget(widget) => {
                        pb::terminal_control_placement::Target::Widget(widget.id().to_owned())
                    }
                    TerminalControlTarget::Action(id) => {
                        pb::terminal_control_placement::Target::TerminalActionId(*id.as_ref())
                    }
                };
                Ok(pb::TerminalControlPlacement {
                    target: Some(target),
                    x: placement.x,
                    y: placement.y,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let variant = TerminalControlVariant::try_from(pb::TerminalControlVariant {
            viewport: Some(pb::TerminalControlFrame {
                width: self.viewport.width,
                height: self.viewport.height,
            }),
            screen: Some(pb::TerminalControlFrame {
                width: self.screen.width,
                height: self.screen.height,
            }),
            placements,
        })
        .map_err(|error| error.to_string())?;
        Ok((&variant).into())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VariantsJson {
    keyboard_hidden: VariantJson,
    keyboard_shown: VariantJson,
}

impl VariantsJson {
    fn decode(self) -> Result<pb::TerminalControlVariants, String> {
        let variants = TerminalControlVariants::try_from(pb::TerminalControlVariants {
            keyboard_hidden: Some(self.keyboard_hidden.decode()?),
            keyboard_shown: Some(self.keyboard_shown.decode()?),
        })
        .map_err(|error| error.to_string())?;
        Ok((&variants).into())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddJson {
    title: String,
    variants: VariantsJson,
}

impl DecodeJson for pb::CreateTerminalControlsRequest {
    type Input = AddJson;
    fn decode(input: AddJson) -> Result<Self, String> {
        let title =
            TerminalControlsTitle::try_new(input.title).map_err(|error| error.to_string())?;
        Ok(Self {
            title: title.to_string(),
            variants: Some(input.variants.decode()?),
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ChangesJson {
    title: Field<String>,
    variants: Field<VariantsJson>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditJson {
    expected_revision: i64,
    changes: ChangesJson,
}

impl DecodeJson for pb::UpdateTerminalControlsRequest {
    type Input = EditJson;
    fn decode(input: EditJson) -> Result<Self, String> {
        let revision = TerminalControlsRevision::try_new(input.expected_revision)
            .map_err(|error| error.to_string())?;
        let changes = pb::TerminalControlsChanges {
            title: input.changes.title.set("title")?,
            variants: input
                .changes
                .variants
                .set("variants")?
                .map(VariantsJson::decode)
                .transpose()?,
        };
        if changes == pb::TerminalControlsChanges::default() {
            return Err("controls edit requires at least one changed field".into());
        }
        let changes =
            TerminalControlsChanges::try_from(changes).map_err(|error| error.to_string())?;
        Ok(Self {
            terminal_controls_id: 0,
            expected_revision: *revision.as_ref(),
            changes: Some((&changes).into()),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppearanceJson {
    target: TargetJson,
    expected_revision: i64,
    opacity_behavior: String,
}

impl DecodeJson for pb::UpdateTerminalControlAppearanceRequest {
    type Input = AppearanceJson;
    fn decode(input: AppearanceJson) -> Result<Self, String> {
        let revision = TerminalControlAppearanceRevision::try_new(input.expected_revision)
            .map_err(|error| error.to_string())?;
        let opacity = TerminalControlOpacityBehavior::try_from(input.opacity_behavior.as_str())
            .map_err(|error| error.to_string())?;
        let target = match input.target.decode()? {
            TerminalControlTarget::Widget(widget) => {
                pb::update_terminal_control_appearance_request::Target::Widget(
                    widget.id().to_owned(),
                )
            }
            TerminalControlTarget::Action(id) => {
                pb::update_terminal_control_appearance_request::Target::TerminalActionId(
                    *id.as_ref(),
                )
            }
        };
        Ok(Self {
            target: Some(target),
            expected_revision: *revision.as_ref(),
            opacity_behavior: i32::from(pb::TerminalControlOpacityBehavior::from(opacity)),
        })
    }
}
