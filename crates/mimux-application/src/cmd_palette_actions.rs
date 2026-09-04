use std::{collections::HashSet, str::FromStr as _};

use anyhow::Context as _;
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
    CmdPaletteActionId, CmdPaletteActionKind, CmdPaletteActionText, CmdPaletteIcon,
    CmdPaletteItemLabel, CmdPaletteKeypress, CmdPaletteKeypressKey, CmdPaletteKeypressModifier,
    CmdPaletteTextAction, TerminalActionTarget, TerminalBuiltInAction, rgb_color::RgbColor,
};

pub mod create_cmd_palette_action;
pub mod delete_cmd_palette_action;
pub mod get_cmd_palette_action_placements;
pub mod get_cmd_palette_actions;
pub mod get_profile_cmd_palette;
pub mod get_profile_keybar;
pub mod replace_cmd_palette_action_placements;
pub mod replace_profile_cmd_palette;
pub mod replace_profile_keybar;
pub mod update_cmd_palette_action;

struct CmdPaletteActionStorage<'action> {
    kind: CmdPaletteActionKind,
    keypress_key: Option<&'action str>,
    keypress_modifier: Option<&'static str>,
    terminal_text: Option<&'action str>,
    terminal_text_submit: bool,
}

struct CmdPaletteActionStoredDefinition {
    keypress_key: Option<String>,
    keypress_modifier: Option<String>,
    terminal_text: Option<String>,
    terminal_text_submit: bool,
}

struct TerminalActionTargetStorage {
    cmd_palette_action_id: Option<i64>,
    built_in_action: Option<&'static str>,
}

fn action_storage(definition: &CmdPaletteActionDefinition) -> CmdPaletteActionStorage<'_> {
    match definition {
        CmdPaletteActionDefinition::Keypress(keypress) => CmdPaletteActionStorage {
            kind: CmdPaletteActionKind::Keypress,
            keypress_key: Some(keypress.key().as_ref()),
            keypress_modifier: keypress.modifier().map(CmdPaletteKeypressModifier::as_str),
            terminal_text: None,
            terminal_text_submit: false,
        },
        CmdPaletteActionDefinition::Text(action) => CmdPaletteActionStorage {
            kind: CmdPaletteActionKind::Text,
            keypress_key: None,
            keypress_modifier: None,
            terminal_text: Some(action.text().as_ref()),
            terminal_text_submit: action.submit(),
        },
    }
}

fn terminal_action_target_storage(target: TerminalActionTarget) -> TerminalActionTargetStorage {
    match target {
        TerminalActionTarget::Custom(action_id) => TerminalActionTargetStorage {
            cmd_palette_action_id: Some(*action_id.as_ref()),
            built_in_action: None,
        },
        TerminalActionTarget::BuiltIn(action) => TerminalActionTargetStorage {
            cmd_palette_action_id: None,
            built_in_action: Some(action.as_str()),
        },
    }
}

async fn find_missing_cmd_palette_action(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    referenced_action_ids: impl IntoIterator<Item = CmdPaletteActionId>,
) -> anyhow::Result<Option<CmdPaletteActionId>> {
    let referenced_action_ids = referenced_action_ids.into_iter().collect::<Vec<_>>();
    let stored_action_ids = sqlx::query_scalar!(
        "SELECT cmd_palette_action_id AS `cmd_palette_action_id!` FROM cmd_palette_action"
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading command palette action identities")?
    .into_iter()
    .map(CmdPaletteActionId::try_new)
    .collect::<Result<HashSet<_>, _>>()
    .context("validating stored command palette action identities")?;
    Ok(referenced_action_ids
        .into_iter()
        .find(|action_id| !stored_action_ids.contains(action_id)))
}

fn decode_cmd_palette_action(
    cmd_palette_action_id: i64,
    cmd_palette_action_kind: &str,
    display_name: Option<String>,
    icon_id: String,
    color_override: Option<String>,
    stored_definition: CmdPaletteActionStoredDefinition,
) -> anyhow::Result<CmdPaletteAction> {
    let id = CmdPaletteActionId::try_new(cmd_palette_action_id)
        .context("validating stored command palette action identity")?;
    let label = display_name
        .map(CmdPaletteItemLabel::try_new)
        .transpose()
        .context("validating stored command palette action label")?;
    let icon = CmdPaletteIcon::try_new(icon_id)
        .context("validating stored command palette action icon")?;
    let color_override = color_override
        .map(RgbColor::try_new)
        .transpose()
        .context("validating stored command palette action color")?;
    let kind = CmdPaletteActionKind::from_str(cmd_palette_action_kind)
        .context("validating stored command palette action kind")?;
    let definition = match (
        kind,
        stored_definition.keypress_key,
        stored_definition.keypress_modifier,
        stored_definition.terminal_text,
        stored_definition.terminal_text_submit,
    ) {
        (CmdPaletteActionKind::Keypress, Some(key), modifier, None, false) => {
            let key = CmdPaletteKeypressKey::try_new(key)
                .context("validating stored command palette action key")?;
            let modifier = modifier
                .map(|value| CmdPaletteKeypressModifier::from_str(&value))
                .transpose()
                .context("validating stored command palette action modifier")?;
            CmdPaletteActionDefinition::Keypress(
                CmdPaletteKeypress::try_new(key, modifier)
                    .context("validating stored command palette action keypress")?,
            )
        }
        (CmdPaletteActionKind::Text, None, None, Some(text), submit) => {
            CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
                CmdPaletteActionText::try_new(text)
                    .context("validating stored command palette action text")?,
                submit,
            ))
        }
        _ => anyhow::bail!(
            "stored command palette action {cmd_palette_action_id} has incomplete fields"
        ),
    };

    Ok(CmdPaletteAction::new(
        id,
        CmdPaletteActionConfiguration::new(label, icon, definition)
            .with_color_override(color_override),
    ))
}

fn decode_terminal_action_target(
    cmd_palette_action_id: Option<i64>,
    built_in_action: Option<&str>,
) -> anyhow::Result<TerminalActionTarget> {
    match (cmd_palette_action_id, built_in_action) {
        (Some(action_id), None) => Ok(TerminalActionTarget::Custom(
            CmdPaletteActionId::try_new(action_id)
                .context("validating stored terminal action reference")?,
        )),
        (None, Some(action)) => Ok(TerminalActionTarget::BuiltIn(
            TerminalBuiltInAction::from_str(action)
                .context("validating stored built-in terminal action")?,
        )),
        _ => anyhow::bail!("stored terminal action target has incomplete fields"),
    }
}
