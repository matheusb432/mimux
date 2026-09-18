use anyhow::Context as _;
use mimux_models::{
    CmdPaletteMenuId, CmdPaletteMenuPlacementOption, TerminalActionId, TerminalActionLabel,
    TerminalActionPlacement, TerminalActionPlacements,
    terminal_keybar::{TerminalKeybar, TerminalKeybarId, TerminalKeybarTitle},
};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct GetTerminalActionPlacements {
    pub terminal_action_id: TerminalActionId,
}

#[derive(Debug, Error)]
pub enum GetTerminalActionPlacementsError {
    #[error("terminal action not found: {0}")]
    NotFound(TerminalActionId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    query: GetTerminalActionPlacements,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalActionPlacements, GetTerminalActionPlacementsError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting terminal action placement read transaction")?;
    ensure_action_exists(&mut transaction, query.terminal_action_id).await?;
    let placements = load_placements(&mut transaction, query.terminal_action_id).await?;
    transaction
        .commit()
        .await
        .context("committing terminal action placement read transaction")?;
    Ok(placements)
}

async fn ensure_action_exists(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: TerminalActionId,
) -> Result<(), GetTerminalActionPlacementsError> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM terminal_action WHERE terminal_action_id = ?1) AS `exists!: bool`",
        action_id.as_ref(),
    )
    .fetch_one(&mut **transaction)
    .await
    .context("resolving terminal action placements")?;
    if !exists {
        return Err(GetTerminalActionPlacementsError::NotFound(action_id));
    }
    Ok(())
}

async fn load_placements(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: TerminalActionId,
) -> anyhow::Result<TerminalActionPlacements> {
    let rows = sqlx::query!(
        "SELECT menu.cmd_palette_menu_id, menu.display_name, menu.cmd_palette_menu_id = menu.root_cmd_palette_menu_id AS `root!: bool`, EXISTS(SELECT 1 FROM cmd_palette_menu_entry AS entry WHERE entry.cmd_palette_menu_id = menu.cmd_palette_menu_id AND terminal_action_id = ?1) AS `placed!: bool` FROM cmd_palette_menu AS menu ORDER BY menu.root_cmd_palette_menu_id, menu.cmd_palette_menu_id LIMIT 16385",
        action_id.as_ref(),
    ).fetch_all(&mut **transaction).await.context("reading menu placements")?;
    let mut menu_options = Vec::with_capacity(rows.len());
    let mut menu_ids = Vec::new();
    for row in rows {
        let id =
            CmdPaletteMenuId::try_new(row.cmd_palette_menu_id).context("decoding menu identity")?;
        menu_options.push(CmdPaletteMenuPlacementOption::new(
            id,
            TerminalActionLabel::try_new(row.display_name).context("decoding menu label")?,
            row.root,
        ));
        if row.placed {
            menu_ids.push(id);
        }
    }
    let rows = sqlx::query!(
        "SELECT keybar.terminal_keybar_id, keybar.title, EXISTS(SELECT 1 FROM terminal_keybar_action AS action WHERE action.terminal_keybar_id = keybar.terminal_keybar_id AND terminal_action_id = ?1) AS `placed!: bool` FROM terminal_keybar AS keybar ORDER BY title, terminal_keybar_id LIMIT 257",
        action_id.as_ref(),
    ).fetch_all(&mut **transaction).await.context("reading keybar placements")?;
    let mut keybar_options = Vec::with_capacity(rows.len());
    let mut keybar_ids = Vec::new();
    for row in rows {
        let id = TerminalKeybarId::try_new(row.terminal_keybar_id)
            .context("decoding keybar identity")?;
        keybar_options.push(TerminalKeybar::new(
            id,
            TerminalKeybarTitle::try_new(row.title).context("decoding keybar title")?,
        ));
        if row.placed {
            keybar_ids.push(id);
        }
    }
    let placement = TerminalActionPlacement::try_new(menu_ids, keybar_ids)
        .context("decoding stored placements")?;
    TerminalActionPlacements::try_new(menu_options, keybar_options, placement)
        .context("decoding placement options")
}
