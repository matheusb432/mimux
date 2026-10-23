use std::collections::HashSet;

use super::{
    Desktop, is_picker_key,
    ports::{DesktopRenderer, NativeSessionTab, NativeTabUpdate},
};

/// Matches native tabs to saved intent and orders the picker after the sessions. A picker
/// appears before the last session tab closes, so the window never empties.
#[cqrsy::command]
pub async fn execute(
    _command: (),
    desktop: &Desktop,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    let inventory = renderer.tabs().await?;
    let sessions = desktop
        .tabs
        .entries
        .iter()
        .map(|tab| (tab, desktop.session_key(&tab.session)))
        .collect::<Vec<_>>();
    let expected: HashSet<&str> = sessions.iter().map(|(_, key)| key.as_str()).collect();
    let session_tab_remains = inventory
        .iter()
        .any(|tab| expected.contains(tab.key.as_str()));
    let picker_needed = !session_tab_remains
        && (!inventory.is_empty() || desktop.tabs.entries.iter().all(|tab| tab.stopped));
    if picker_needed && !inventory.iter().any(|tab| is_picker_key(&tab.key)) {
        renderer.create_picker_tab().await?;
    }
    let close: Vec<_> = inventory
        .iter()
        .filter(|tab| !is_picker_key(&tab.key) && !expected.contains(tab.key.as_str()))
        .map(|tab| tab.id)
        .collect();
    let mut create = Vec::new();
    for (tab, key) in &sessions {
        if !inventory.iter().any(|tab| tab.key == *key) && !tab.stopped {
            create.push(NativeSessionTab {
                key: key.clone(),
                session: tab.session.clone(),
                title: desktop.tab_title(&tab.session),
                project: desktop.tab_project(&tab.session),
            });
        }
    }
    let order: Vec<_> = sessions.into_iter().map(|(_, key)| key).collect();
    let retained_order = order
        .iter()
        .filter(|key| inventory.iter().any(|tab| &tab.key == *key))
        .map(String::as_str)
        .chain(
            inventory
                .iter()
                .filter(|tab| is_picker_key(&tab.key))
                .map(|tab| tab.key.as_str()),
        );
    if close.is_empty()
        && create.is_empty()
        && inventory
            .iter()
            .map(|tab| tab.key.as_str())
            .eq(retained_order)
    {
        return Ok(());
    }
    renderer
        .update_tabs(&NativeTabUpdate {
            close,
            create,
            order,
        })
        .await
}

/// Closes picker tabs when another tab can take their place.
pub(super) async fn dismiss_picker(renderer: &impl DesktopRenderer) -> anyhow::Result<()> {
    let tabs = renderer.tabs().await?;
    if tabs.iter().all(|tab| is_picker_key(&tab.key)) {
        return Ok(());
    }
    for tab in tabs.iter().filter(|tab| is_picker_key(&tab.key)) {
        renderer.close_tab(tab.id).await?;
    }
    Ok(())
}
