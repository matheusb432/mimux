use std::collections::HashMap;

use anyhow::Context as _;
use mimux_models::{
    TerminalActionId,
    terminal_controls::{
        TerminalControlFrame, TerminalControlPlacement, TerminalControlPoint,
        TerminalControlTarget, TerminalControlVariant, TerminalControlVariants,
        TerminalControlWidget, TerminalControls, TerminalControlsCatalog, TerminalControlsId,
        TerminalControlsRevision, TerminalControlsTitle,
    },
};
use sqlx::Acquire as _;

use super::TerminalControlsError;

#[derive(Debug)]
pub struct ListTerminalControls;
#[cqrsy::query]
pub async fn execute(
    _: ListTerminalControls,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalControlsCatalog, TerminalControlsError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting control arrangements read")?;
    let rows = sqlx::query!("SELECT terminal_controls_id, title, revision FROM terminal_controls ORDER BY title, terminal_controls_id LIMIT 257").fetch_all(&mut *transaction).await.context("reading control arrangements")?;
    let variants = sqlx::query!("SELECT terminal_controls_id, keyboard_shown AS `keyboard_shown!: bool`, viewport_width, viewport_height, screen_width, screen_height FROM terminal_control_variant LIMIT 513").fetch_all(&mut *transaction).await.context("reading control dimensions")?;
    let placements = sqlx::query!("SELECT placement.terminal_controls_id, placement.keyboard_shown AS `keyboard_shown!: bool`, control.widget, control.terminal_action_id, placement.x, placement.y FROM terminal_control_placement placement JOIN terminal_control control USING (terminal_control_id) ORDER BY placement.terminal_controls_id, placement.keyboard_shown, placement.position LIMIT 6145").fetch_all(&mut *transaction).await.context("reading control positions")?;
    let mut groups = HashMap::<_, Vec<TerminalControlPlacement>>::new();
    for row in placements {
        let target = match (row.widget, row.terminal_action_id) {
            (Some(widget), None) => TerminalControlTarget::Widget(
                TerminalControlWidget::try_from(widget.as_str())
                    .context("decoding control widget")?,
            ),
            (None, Some(id)) => TerminalControlTarget::Action(
                TerminalActionId::try_new(id).context("decoding control action identity")?,
            ),
            _ => return Err(anyhow::anyhow!("invalid stored control target").into()),
        };
        groups
            .entry((row.terminal_controls_id, row.keyboard_shown))
            .or_default()
            .push(TerminalControlPlacement::new(
                target,
                TerminalControlPoint::try_new(row.x, row.y)
                    .context("decoding control coordinates")?,
            ));
    }
    let mut decoded = HashMap::new();
    for row in variants {
        let key = (row.terminal_controls_id, row.keyboard_shown);
        let variant = TerminalControlVariant::try_new(
            TerminalControlFrame::try_new(row.viewport_width, row.viewport_height)
                .context("decoding control viewport")?,
            TerminalControlFrame::try_new(row.screen_width, row.screen_height)
                .context("decoding control screen")?,
            groups.remove(&key).unwrap_or_default(),
        )
        .context("decoding control variant")?;
        decoded.insert(key, variant);
    }
    let controls = rows
        .into_iter()
        .map(|row| {
            let hidden = decoded
                .remove(&(row.terminal_controls_id, false))
                .context("missing keyboard-hidden controls")?;
            let shown = decoded
                .remove(&(row.terminal_controls_id, true))
                .context("missing keyboard-shown controls")?;
            Ok(TerminalControls::new(
                TerminalControlsId::try_new(row.terminal_controls_id)
                    .context("decoding control identity")?,
                TerminalControlsTitle::try_new(row.title).context("decoding control title")?,
                TerminalControlsRevision::try_new(row.revision)
                    .context("decoding control revision")?,
                TerminalControlVariants::new(hidden, shown),
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    transaction
        .commit()
        .await
        .context("committing control arrangements read")?;
    TerminalControlsCatalog::try_new(controls)
        .context("decoding control arrangement catalog")
        .map_err(Into::into)
}
