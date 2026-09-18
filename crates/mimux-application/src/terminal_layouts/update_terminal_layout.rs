use anyhow::Context;
use mimux_models::{
    SetField,
    terminal_layout::{TerminalLayoutChanges, TerminalLayoutId},
};

use super::{TerminalLayoutError, write_error};
#[derive(Debug)]
pub struct UpdateTerminalLayout {
    pub id: TerminalLayoutId,
    pub changes: TerminalLayoutChanges,
}
#[cqrsy::command]
pub async fn execute(
    command: UpdateTerminalLayout,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalLayoutError> {
    let changes = command.changes;
    let title = match changes.title {
        SetField::Set(value) => Some(value.into_inner()),
        SetField::NoAction => None,
    };
    let icon = match changes.icon {
        SetField::Set(value) => Some(value.into_inner()),
        SetField::NoAction => None,
    };
    let color = match changes.color {
        SetField::Set(value) => Some(value.to_string()),
        SetField::NoAction => None,
    };
    let menu_id = match changes.menu_id {
        SetField::Set(value) => Some(*value.as_ref()),
        SetField::NoAction => None,
    };
    let keybar_id = match changes.keybar_id {
        SetField::Set(value) => Some(*value.as_ref()),
        SetField::NoAction => None,
    };
    let controls_id = changes.controls_id.map(|id| *id.as_ref()).into_option();
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting layout update")?;
    if let Some(menu_id) = menu_id {
        let exists = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM cmd_palette_menu WHERE cmd_palette_menu_id = ?1 AND root_cmd_palette_menu_id = ?1) AS `exists!: bool`",menu_id).fetch_one(&mut *transaction).await.context("resolving layout menu")?;
        if !exists {
            return Err(TerminalLayoutError::SetupNotFound);
        }
    }
    if let Some(keybar_id) = keybar_id {
        let exists = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM terminal_keybar WHERE terminal_keybar_id = ?1) AS `exists!: bool`",keybar_id).fetch_one(&mut *transaction).await.context("resolving layout keybar")?;
        if !exists {
            return Err(TerminalLayoutError::SetupNotFound);
        }
    }
    let result = sqlx::query!("UPDATE terminal_layout SET title = COALESCE(?2, title), icon_id = COALESCE(?3, icon_id), color = COALESCE(?4, color), cmd_palette_menu_id = COALESCE(?5, cmd_palette_menu_id), terminal_keybar_id = COALESCE(?6, terminal_keybar_id) WHERE terminal_layout_id = ?1",
        command.id.as_ref(), title, icon, color, menu_id, keybar_id,
    ).execute(&mut *transaction).await.map_err(write_error)?;
    if result.rows_affected() == 0 {
        return Err(TerminalLayoutError::NotFound);
    }
    if let Some(controls_id) = controls_id {
        let exists = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM terminal_controls WHERE terminal_controls_id = ?1) AS `exists!: bool`",controls_id).fetch_one(&mut *transaction).await.context("resolving layout controls")?;
        if !exists {
            return Err(TerminalLayoutError::SetupNotFound);
        }
        sqlx::query!("UPDATE terminal_layout_controls SET terminal_controls_id = ?2 WHERE terminal_layout_id = ?1",command.id.as_ref(),controls_id).execute(&mut *transaction).await.map_err(write_error)?;
    }
    transaction
        .commit()
        .await
        .context("committing layout update")?;
    Ok(())
}
