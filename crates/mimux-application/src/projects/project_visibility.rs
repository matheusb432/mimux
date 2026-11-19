//! What a project leaving or rejoining the active set does to the profiles and tabs that show it.

use mimux_models::ProjectId;

use crate::{
    ports::app_db::AppDb,
    profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore,
    profiles::profile_project_store::ProfileProjectStore,
};

/// Hides a project that stops being active: it keeps its profile memberships without positions,
/// and its saved tabs close.
pub(crate) async fn hide<Db: AppDb>(
    db: &Db,
    project_id: &ProjectId,
    tx: &mut Db::Transaction,
) -> anyhow::Result<()> {
    let memberships = db.profiles().project_memberships(project_id, tx).await?;
    db.profiles()
        .clear_project_positions(project_id, tx)
        .await?;
    db.terminal_tabs().close_for_project(project_id, tx).await?;
    for membership in memberships {
        if let Some(position) = membership.position {
            db.profiles()
                .compact_project_positions_after(membership.profile_id, position, tx)
                .await?;
        }
    }
    Ok(())
}

/// Shows a project that becomes active again last in each profile that retained it.
pub(crate) async fn show<Db: AppDb>(
    db: &Db,
    project_id: &ProjectId,
    tx: &mut Db::Transaction,
) -> anyhow::Result<()> {
    db.profiles().append_project_positions(project_id, tx).await
}
