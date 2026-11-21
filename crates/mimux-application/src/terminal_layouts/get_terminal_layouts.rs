use std::collections::BTreeMap;

use anyhow::Context;
use mimux_models::{
    CmdPaletteMenuId,
    rgb_color::RgbColor,
    terminal_activity::TerminalTool,
    terminal_controls::TerminalControlsId,
    terminal_keybar::TerminalKeybarId,
    terminal_layout::{
        TerminalLayout, TerminalLayoutCatalog, TerminalLayoutConfiguration, TerminalLayoutIcon,
        TerminalLayoutId, TerminalLayoutTitle,
    },
};
use sqlx::Acquire as _;

use super::TerminalLayoutError;

#[derive(Debug)]
pub struct GetTerminalLayouts;
#[cqrsy::query]
pub async fn execute(
    _: GetTerminalLayouts,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalLayoutCatalog, TerminalLayoutError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting layout catalog read")?;
    let rows = sqlx::query!("SELECT terminal_layout_id, title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id, terminal_controls_id FROM terminal_layout JOIN terminal_layout_controls USING (terminal_layout_id) ORDER BY title, terminal_layout_id LIMIT 257")
        .fetch_all(&mut *transaction).await.context("reading terminal layouts")?;
    let layouts = rows
        .into_iter()
        .map(|row| {
            Ok(TerminalLayout::new(
                TerminalLayoutId::try_new(row.terminal_layout_id)
                    .context("decoding layout identity")?,
                TerminalLayoutConfiguration::new(
                    TerminalLayoutTitle::try_new(row.title).context("decoding layout title")?,
                    TerminalLayoutIcon::try_new(row.icon_id).context("decoding layout icon")?,
                    RgbColor::try_new(&row.color).context("decoding layout color")?,
                    CmdPaletteMenuId::try_new(row.cmd_palette_menu_id)
                        .context("decoding layout menu")?,
                    TerminalKeybarId::try_new(row.terminal_keybar_id)
                        .context("decoding layout keybar")?,
                    TerminalControlsId::try_new(row.terminal_controls_id)
                        .context("decoding layout controls")?,
                ),
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let default_id = sqlx::query_scalar!(
        "SELECT default_terminal_layout_id FROM system_settings WHERE system_settings_id = 1"
    )
    .fetch_one(&mut *transaction)
    .await
    .context("reading default terminal layout")?;
    let tool_layout_ids = sqlx::query!(
        "SELECT terminal_tool, terminal_layout_id AS `terminal_layout_id!: i64` FROM terminal_tool_layout WHERE terminal_layout_id IS NOT NULL"
    )
    .fetch_all(&mut *transaction)
    .await
    .context("reading tools' layouts")?
    .into_iter()
    .map(|row| {
        Ok((
            TerminalTool::parse(&row.terminal_tool).context("decoding a tool's name")?,
            TerminalLayoutId::try_new(row.terminal_layout_id)
                .context("decoding a tool's layout")?,
        ))
    })
    .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
    let catalog = TerminalLayoutCatalog::try_new(
        layouts,
        TerminalLayoutId::try_new(default_id).context("decoding default layout")?,
        tool_layout_ids,
    )
    .context("decoding layout catalog")?;
    transaction
        .commit()
        .await
        .context("committing layout catalog read")?;
    Ok(catalog)
}
