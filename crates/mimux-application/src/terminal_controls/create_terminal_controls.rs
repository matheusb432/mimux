use anyhow::Context as _;
use mimux_models::terminal_controls::{
    TerminalControlVariants, TerminalControlsId, TerminalControlsTitle,
};

use super::{TerminalControlsError, write_error, write_variants};

#[derive(Debug)]
pub struct CreateTerminalControls {
    pub title: TerminalControlsTitle,
    pub variants: TerminalControlVariants,
}
#[cqrsy::command]
pub async fn execute(
    command: CreateTerminalControls,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalControlsId, TerminalControlsError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting control arrangement creation")?;
    let count = sqlx::query_scalar!("SELECT COUNT(*) FROM terminal_controls")
        .fetch_one(&mut *transaction)
        .await
        .context("counting control arrangements")?;
    if count >= 256 {
        return Err(TerminalControlsError::LimitReached);
    }
    let id = sqlx::query_scalar!("INSERT INTO terminal_controls (title) VALUES (?1) RETURNING terminal_controls_id AS `id!: i64`",command.title.as_ref()).fetch_all(&mut *transaction).await.map_err(write_error)?
        .pop().context("created control arrangement row is missing")?;
    let id = TerminalControlsId::try_new(id).context("decoding control arrangement identity")?;
    write_variants(id, &command.variants, &mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing control arrangement creation")?;
    Ok(id)
}
