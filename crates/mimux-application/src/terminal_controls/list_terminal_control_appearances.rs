use anyhow::Context as _;
use mimux_models::{
    TerminalActionId,
    terminal_controls::{
        TERMINAL_CONTROL_APPEARANCES_MAX, TerminalControlAppearance,
        TerminalControlAppearanceCatalog, TerminalControlAppearanceRevision,
        TerminalControlOpacityBehavior, TerminalControlTarget, TerminalControlWidget,
    },
};

use super::TerminalControlsError;

#[derive(Debug)]
pub struct ListTerminalControlAppearances;

#[cqrsy::query]
pub async fn execute(
    _: ListTerminalControlAppearances,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalControlAppearanceCatalog, TerminalControlsError> {
    let limit = i64::try_from(TERMINAL_CONTROL_APPEARANCES_MAX + 1)
        .context("bounding terminal control appearance catalog")?;
    let rows = sqlx::query!(
        "SELECT widget, terminal_action_id, opacity_behavior, revision FROM terminal_control ORDER BY terminal_control_id LIMIT ?1",
        limit,
    )
    .fetch_all(connection)
    .await
    .context("reading terminal control appearances")?;
    let appearances = rows
        .into_iter()
        .map(|row| {
            let target = match (row.widget, row.terminal_action_id) {
                (Some(widget), None) => TerminalControlTarget::Widget(
                    TerminalControlWidget::try_from(widget.as_str())
                        .context("decoding terminal control widget")?,
                ),
                (None, Some(id)) => TerminalControlTarget::Action(
                    TerminalActionId::try_new(id)
                        .context("decoding terminal control action identity")?,
                ),
                _ => anyhow::bail!("invalid stored terminal control target"),
            };
            Ok(TerminalControlAppearance::new(
                target,
                TerminalControlOpacityBehavior::try_from(row.opacity_behavior.as_str())
                    .context("decoding terminal control opacity behavior")?,
                TerminalControlAppearanceRevision::try_new(row.revision)
                    .context("decoding terminal control appearance revision")?,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    TerminalControlAppearanceCatalog::try_new(appearances)
        .context("decoding terminal control appearance catalog")
        .map_err(Into::into)
}
