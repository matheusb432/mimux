use anyhow::Context;
use mimux_models::terminal_layout::{TerminalLayoutConfiguration, TerminalLayoutId};

use super::{TerminalLayoutError, ensure_setups_exist, write_error};

#[derive(Debug)]
pub struct CreateTerminalLayout {
    pub configuration: TerminalLayoutConfiguration,
}
#[cqrsy::command]
pub async fn execute(
    command: CreateTerminalLayout,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalLayoutId, TerminalLayoutError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting layout creation")?;
    let count = sqlx::query_scalar!("SELECT COUNT(*) FROM terminal_layout")
        .fetch_one(&mut *transaction)
        .await
        .context("counting layouts")?;
    if count >= 256 {
        return Err(TerminalLayoutError::LimitReached);
    }
    ensure_setups_exist(&mut transaction, &command.configuration).await?;
    let configuration = command.configuration;
    let color = configuration.color().to_string();
    let menu_id = configuration.menu_id();
    let keybar_id = configuration.keybar_id();
    let id = sqlx::query_scalar!("INSERT INTO terminal_layout (title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id) VALUES (?1, ?2, ?3, ?4, ?5) RETURNING terminal_layout_id AS `id!: i64`",
        configuration.title().as_ref(), configuration.icon().as_ref(), color, menu_id.as_ref(), keybar_id.as_ref(),
    ).fetch_all(&mut *transaction).await.map_err(write_error)?
        .pop().context("created terminal layout row is missing")?;
    let controls_id = configuration.controls_id();
    sqlx::query!("INSERT INTO terminal_layout_controls (terminal_layout_id, terminal_controls_id) VALUES (?1, ?2)",id,controls_id.as_ref()).execute(&mut *transaction).await.map_err(write_error)?;
    let id = TerminalLayoutId::try_new(id).context("decoding created layout identity")?;
    transaction
        .commit()
        .await
        .context("committing layout creation")?;
    Ok(id)
}
