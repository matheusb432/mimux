use super::{Desktop, ports::DesktopRenderer};

/// Gives each session tab the title the tab title mode composes.
#[cqrsy::command]
pub async fn execute(
    _command: (),
    desktop: &Desktop,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    for tab in renderer.tabs().await? {
        let Some(session) = desktop.session_for_key(&tab.key) else {
            continue;
        };
        let title = desktop.tab_title(&session);
        if tab.title != title {
            renderer.set_tab_title(tab.id, &title).await?;
        }
    }
    Ok(())
}
