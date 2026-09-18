use std::collections::HashSet;

use anyhow::Context as _;
use mimux_models::{
    TerminalAction, TerminalActionAppearance, TerminalActionConfiguration,
    TerminalActionDefinition, TerminalActionIcon, TerminalActionId, TerminalActionLabel,
    TerminalKeyCombinationModifier, rgb_color::RgbColor,
};

pub mod create_terminal_action;
pub mod delete_terminal_action;
pub mod get_cmd_palette_menu_graph;
pub mod get_terminal_action_placements;
pub mod get_terminal_actions;
pub mod get_terminal_keybar;
pub mod replace_cmd_palette_menu_graph;
pub mod replace_terminal_action_placements;
pub mod replace_terminal_keybar;
pub mod update_terminal_action;

async fn find_missing_terminal_action(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    referenced_action_ids: impl IntoIterator<Item = TerminalActionId>,
) -> anyhow::Result<Option<TerminalActionId>> {
    let referenced_action_ids = referenced_action_ids.into_iter().collect::<Vec<_>>();
    let stored_action_ids = sqlx::query_scalar!(
        "SELECT terminal_action_id AS `terminal_action_id!` FROM terminal_action"
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading terminal action identities")?
    .into_iter()
    .map(TerminalActionId::try_new)
    .collect::<Result<HashSet<_>, _>>()
    .context("validating stored terminal action identities")?;
    Ok(referenced_action_ids
        .into_iter()
        .find(|action_id| !stored_action_ids.contains(action_id)))
}

fn decode_terminal_action(
    id: i64,
    label: Option<String>,
    icon: Option<String>,
    color: Option<String>,
    definition: TerminalActionDefinition,
) -> anyhow::Result<TerminalAction> {
    let appearance = icon
        .map(|icon| -> anyhow::Result<_> {
            Ok(TerminalActionAppearance::new(
                label.map(TerminalActionLabel::try_new).transpose()?,
                TerminalActionIcon::try_new(icon)?,
                color.map(RgbColor::try_new).transpose()?,
            ))
        })
        .transpose()
        .context("decoding terminal action appearance")?;
    Ok(TerminalAction::new(
        TerminalActionId::try_new(id).context("decoding terminal action identity")?,
        TerminalActionConfiguration::with_default_appearance(definition)
            .with_appearance(appearance),
    ))
}

async fn insert_definition(
    connection: &mut sqlx::SqliteConnection,
    id: TerminalActionId,
    definition: &TerminalActionDefinition,
) -> anyhow::Result<()> {
    match definition {
        TerminalActionDefinition::Text(text) => {
            sqlx::query!("INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) VALUES (?1, ?2, ?3)", id.as_ref(), text.text().as_ref(), text.submit()).execute(connection).await?;
        }
        TerminalActionDefinition::KeyCombination(keys) => {
            let modifier = keys.modifier().map(TerminalKeyCombinationModifier::as_str);
            sqlx::query!("INSERT INTO terminal_action_key_combination (terminal_action_id, key, modifier) VALUES (?1, ?2, ?3)", id.as_ref(), keys.key().as_ref(), modifier).execute(connection).await?;
        }
        TerminalActionDefinition::BuiltIn(_) => {
            anyhow::bail!("built-in definitions are supplied by the application")
        }
    }
    Ok(())
}

pub mod create_cmd_palette_menu_graph;
pub mod create_terminal_keybar;
pub mod delete_cmd_palette_menu_graph;
pub mod delete_terminal_keybar;
