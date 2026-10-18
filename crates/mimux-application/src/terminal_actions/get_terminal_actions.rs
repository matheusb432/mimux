use std::str::FromStr as _;

use anyhow::Context as _;
use mimux_models::{
    TerminalAction, TerminalActionDefinition, TerminalActionId, TerminalActionText,
    TerminalBuiltInAction, TerminalKeyCombination, TerminalKeyCombinationKey,
    TerminalKeyCombinationModifier, TerminalTextAction,
};
use sqlx::Acquire as _;
use thiserror::Error;

use super::decode_terminal_action;

#[derive(Debug)]
pub struct GetTerminalActions;
#[derive(Debug, Error)]
pub enum GetTerminalActionsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}
#[cqrsy::query]
pub async fn execute(
    _: GetTerminalActions,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<TerminalAction>, GetTerminalActionsError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting terminal action read")?;
    let actions = load_terminal_actions(&mut transaction, None).await?;
    transaction
        .commit()
        .await
        .context("committing terminal action read")?;
    Ok(actions)
}

pub(super) async fn load_terminal_actions(
    connection: &mut sqlx::SqliteConnection,
    action_id: Option<TerminalActionId>,
) -> anyhow::Result<Vec<TerminalAction>> {
    let action_id = action_id.map(|id| *id.as_ref());
    let mut actions = Vec::new();
    let texts = sqlx::query!(
        r#"SELECT a.terminal_action_id AS "id!", a.display_name, a.icon_id, a.color_override, t.terminal_text, t.submit AS "submit!: bool"
        FROM terminal_action a JOIN terminal_action_text t USING (terminal_action_id) WHERE ?1 IS NULL OR a.terminal_action_id = ?1"#, action_id
    ).fetch_all(&mut *connection).await.context("reading text actions")?;
    for row in texts {
        let definition = TerminalActionDefinition::Text(TerminalTextAction::new(
            TerminalActionText::try_new(row.terminal_text)?,
            row.submit,
        ));
        actions.push(decode_terminal_action(
            row.id,
            row.display_name,
            row.icon_id,
            row.color_override,
            definition,
        )?);
    }
    let keys = sqlx::query!(
        r#"SELECT a.terminal_action_id AS "id!", a.display_name, a.icon_id, a.color_override, k.key, k.modifier
        FROM terminal_action a JOIN terminal_action_key_combination k USING (terminal_action_id) WHERE ?1 IS NULL OR a.terminal_action_id = ?1"#, action_id
    ).fetch_all(&mut *connection).await.context("reading key combination actions")?;
    for row in keys {
        let modifier = row
            .modifier
            .map(|value| TerminalKeyCombinationModifier::from_str(&value))
            .transpose()?;
        let definition = TerminalActionDefinition::KeyCombination(TerminalKeyCombination::try_new(
            row.key.parse::<TerminalKeyCombinationKey>()?,
            modifier,
        )?);
        actions.push(decode_terminal_action(
            row.id,
            row.display_name,
            row.icon_id,
            row.color_override,
            definition,
        )?);
    }
    let built_ins = sqlx::query!(
        r#"SELECT a.terminal_action_id AS "id!", a.display_name, a.icon_id, a.color_override, b.built_in_action AS "built_in_action!"
        FROM terminal_action a JOIN terminal_action_built_in b USING (terminal_action_id) WHERE ?1 IS NULL OR a.terminal_action_id = ?1"#, action_id
    ).fetch_all(connection).await.context("reading built-in actions")?;
    for row in built_ins {
        let definition = TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::from_str(
            &row.built_in_action,
        )?);
        actions.push(decode_terminal_action(
            row.id,
            row.display_name,
            row.icon_id,
            row.color_override,
            definition,
        )?);
    }
    actions.sort_by_cached_key(|action| {
        (
            action.label().map(|label| label.as_ref().to_lowercase()),
            action.id(),
        )
    });
    Ok(actions)
}
