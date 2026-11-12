pub mod create_terminal_controls;
pub mod delete_terminal_controls;
pub mod list_terminal_control_appearances;
pub mod list_terminal_controls;
pub mod update_terminal_control_appearance;
pub mod update_terminal_controls;

use anyhow::Context as _;
use mimux_models::terminal_controls::{
    TerminalControlTarget, TerminalControlVariants, TerminalControlsId, TerminalControlsRevision,
};

#[derive(Debug, thiserror::Error)]
pub enum TerminalControlsError {
    #[error("control arrangement not found")]
    NotFound,
    #[error("control arrangement changed since it was loaded")]
    Conflict,
    #[error("control arrangement title already exists")]
    TitleAlreadyExists,
    #[error("control arrangement is used by a terminal layout")]
    InUse,
    #[error("terminal control not found")]
    ControlNotFound,
    #[error("control arrangement limit reached")]
    LimitReached,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}
fn write_error(error: sqlx::Error) -> TerminalControlsError {
    match error.as_database_error() {
        Some(error) if error.kind() == sqlx::error::ErrorKind::UniqueViolation => {
            TerminalControlsError::TitleAlreadyExists
        }
        Some(error)
            if error.kind() == sqlx::error::ErrorKind::ForeignKeyViolation
                || error.code().as_deref() == Some("1811") =>
        {
            TerminalControlsError::InUse
        }
        _ => TerminalControlsError::Unexpected(
            anyhow::Error::new(error).context("writing control arrangement"),
        ),
    }
}

async fn require_revision(
    id: TerminalControlsId,
    expected_revision: TerminalControlsRevision,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalControlsError> {
    let revision = sqlx::query_scalar!(
        "SELECT revision FROM terminal_controls WHERE terminal_controls_id = ?1",
        id.as_ref()
    )
    .fetch_optional(connection)
    .await
    .context("reading control arrangement revision")?
    .ok_or(TerminalControlsError::NotFound)?;
    if revision != *expected_revision.as_ref() {
        return Err(TerminalControlsError::Conflict);
    }
    Ok(())
}

async fn write_variants(
    id: TerminalControlsId,
    variants: &TerminalControlVariants,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalControlsError> {
    sqlx::query!(
        "DELETE FROM terminal_control_variant WHERE terminal_controls_id = ?1",
        id.as_ref()
    )
    .execute(&mut *connection)
    .await
    .context("replacing control variants")?;
    for shown in [false, true] {
        let variant = variants.variant(shown);
        let viewport = variant.viewport();
        let screen = variant.screen();
        let (width, height, screen_width, screen_height) = (
            viewport.width(),
            viewport.height(),
            screen.width(),
            screen.height(),
        );
        sqlx::query!("INSERT INTO terminal_control_variant (terminal_controls_id, keyboard_shown, viewport_width, viewport_height, screen_width, screen_height) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",id.as_ref(),shown,width,height,screen_width,screen_height).execute(&mut *connection).await.context("saving control variant dimensions")?;
        for (position, placement) in variant.placements().iter().enumerate() {
            let position = i64::try_from(position).context("positioning terminal control")?;
            let (widget, action_id) = terminal_control_target_columns(placement.target());
            let (x, y) = (placement.point().x(), placement.point().y());
            let result = sqlx::query!(
                "INSERT INTO terminal_control_placement (terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y) \
                 SELECT ?1, ?2, ?3, terminal_control_id, ?4, ?5 FROM terminal_control \
                 WHERE widget = ?6 OR terminal_action_id = ?7",
                id.as_ref(), shown, position, x, y, widget, action_id,
            )
            .execute(&mut *connection)
            .await
            .context("saving terminal control position")?;
            if result.rows_affected() == 0 {
                return Err(TerminalControlsError::ControlNotFound);
            }
        }
    }
    Ok(())
}

fn terminal_control_target_columns(
    target: TerminalControlTarget,
) -> (Option<&'static str>, Option<i64>) {
    match target {
        TerminalControlTarget::Widget(widget) => (Some(widget.id()), None),
        TerminalControlTarget::Action(id) => (None, Some(*id.as_ref())),
    }
}
