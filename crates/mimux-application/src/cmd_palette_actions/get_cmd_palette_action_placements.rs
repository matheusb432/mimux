use anyhow::Context as _;
use mimux_models::{
    CmdPaletteActionId, CmdPaletteActionPlacement, CmdPaletteActionProfilePlacement,
    CmdPaletteItemLabel, CmdPaletteMenuId, CmdPaletteMenuPlacementOption, ProfileId, ProfileName,
};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct GetCmdPaletteActionPlacements {
    pub cmd_palette_action_id: CmdPaletteActionId,
}

#[derive(Debug, Error)]
pub enum GetCmdPaletteActionPlacementsError {
    #[error("command palette action not found: {0}")]
    NotFound(CmdPaletteActionId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

struct ProfilePlacementBuilder {
    profile_id: ProfileId,
    profile_name: ProfileName,
    menu_options: Vec<CmdPaletteMenuPlacementOption>,
    placed_menu_ids: Vec<CmdPaletteMenuId>,
    keybar: bool,
}

impl ProfilePlacementBuilder {
    fn build(self) -> anyhow::Result<CmdPaletteActionProfilePlacement> {
        let placement =
            CmdPaletteActionPlacement::try_new(self.profile_id, self.placed_menu_ids, self.keybar)
                .context("validating stored command palette action placement")?;
        CmdPaletteActionProfilePlacement::try_new(self.profile_name, self.menu_options, placement)
            .context("validating stored command palette action profile context")
    }
}

#[cqrsy::query]
pub async fn execute(
    query: GetCmdPaletteActionPlacements,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<CmdPaletteActionProfilePlacement>, GetCmdPaletteActionPlacementsError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting command palette action placement read transaction")?;
    ensure_action_exists(&mut transaction, query.cmd_palette_action_id).await?;
    let placements = load_profile_placements(&mut transaction, query.cmd_palette_action_id).await?;
    transaction
        .commit()
        .await
        .context("committing command palette action placement read transaction")?;
    Ok(placements)
}

async fn ensure_action_exists(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
) -> Result<(), GetCmdPaletteActionPlacementsError> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM cmd_palette_action WHERE cmd_palette_action_id = ?1) AS `exists!: bool`",
        action_id.as_ref(),
    )
    .fetch_one(&mut **transaction)
    .await
    .context("resolving command palette action placements")?;
    if !exists {
        return Err(GetCmdPaletteActionPlacementsError::NotFound(action_id));
    }
    Ok(())
}

async fn load_profile_placements(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
) -> anyhow::Result<Vec<CmdPaletteActionProfilePlacement>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile.name AS "profile_name!",
            cmd_palette_menu.cmd_palette_menu_id AS "cmd_palette_menu_id!",
            cmd_palette_menu.display_name AS "menu_label!",
            (profile_cmd_palette.cmd_palette_menu_id = cmd_palette_menu.cmd_palette_menu_id)
                AS "is_root!: bool",
            EXISTS (
                SELECT 1
                FROM cmd_palette_menu_entry
                WHERE cmd_palette_menu_entry.cmd_palette_menu_id =
                    cmd_palette_menu.cmd_palette_menu_id
                  AND cmd_palette_menu_entry.cmd_palette_action_id = ?1
            ) AS "is_placed!: bool",
            EXISTS (
                SELECT 1
                FROM profile_keybar_action
                WHERE profile_keybar_action.profile_id = profile.profile_id
                  AND profile_keybar_action.cmd_palette_action_id = ?1
            ) AS "is_in_keybar!: bool"
        FROM profile
        JOIN profile_cmd_palette
          ON profile_cmd_palette.profile_id = profile.profile_id
        JOIN cmd_palette_menu
          ON cmd_palette_menu.profile_id = profile.profile_id
        ORDER BY profile.position, cmd_palette_menu.cmd_palette_menu_id
        "#,
        action_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading command palette action placements")?;

    let mut builders = Vec::<ProfilePlacementBuilder>::new();
    for row in rows {
        if builders
            .last()
            .is_none_or(|builder| *builder.profile_id.as_ref() != row.profile_id)
        {
            builders.push(ProfilePlacementBuilder {
                profile_id: ProfileId::try_new(row.profile_id)
                    .context("validating stored profile identity")?,
                profile_name: ProfileName::try_new(row.profile_name)
                    .context("validating stored profile name")?,
                menu_options: Vec::new(),
                placed_menu_ids: Vec::new(),
                keybar: row.is_in_keybar,
            });
        }
        let builder = builders
            .last_mut()
            .context("grouping command palette placement with its profile")?;
        let menu_id = CmdPaletteMenuId::try_new(row.cmd_palette_menu_id)
            .context("validating stored command palette menu identity")?;
        builder
            .menu_options
            .push(CmdPaletteMenuPlacementOption::new(
                menu_id,
                CmdPaletteItemLabel::try_new(row.menu_label)
                    .context("validating stored command palette menu label")?,
                row.is_root,
            ));
        if row.is_placed {
            builder.placed_menu_ids.push(menu_id);
        }
    }

    builders
        .into_iter()
        .map(ProfilePlacementBuilder::build)
        .collect()
}
