use mimux_models::HostSession;

use super::{
    Desktop,
    ports::{DesktopClient, DesktopRenderer},
    reconcile_desktop_tabs,
};

#[cqrsy::command]
pub async fn execute(
    session: HostSession,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        desktop.connected,
        "desktop is reconnecting; saved tabs have been preserved"
    );
    anyhow::ensure!(
        desktop.has_tab(&session),
        "session is not an open desktop tab"
    );
    client.close_tab(desktop.profile_id, &session).await?;
    desktop.remove_tab(&session);
    reconcile_desktop_tabs::execute((), desktop, renderer).await
}
