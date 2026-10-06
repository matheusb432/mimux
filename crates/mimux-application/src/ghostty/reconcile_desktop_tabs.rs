use std::collections::HashSet;

use mimux_models::SessionName;

use super::{Desktop, is_picker_key, ports::DesktopRenderer};

/// Matches native tabs to saved intent and orders the picker after the sessions. A picker
/// appears before the last session tab closes, so the window never empties.
#[cqrsy::command]
pub async fn execute(
    _command: (),
    desktop: &Desktop,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    let mut inventory = renderer.tabs().await?;
    let sessions = desktop
        .state
        .tabs
        .iter()
        .map(|session| {
            let session = SessionName::try_new(session.to_owned())?;
            let key = desktop.session_key(&session);
            Ok((session, key))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let expected: HashSet<&str> = sessions.iter().map(|(_, key)| key.as_str()).collect();
    let session_tab_remains = inventory
        .iter()
        .any(|tab| expected.contains(tab.key.as_str()));
    let picker_needed = !session_tab_remains
        && (!inventory.is_empty()
            || desktop
                .state
                .tabs
                .iter()
                .all(|session| desktop.state.stopped.contains(session)));
    let mut changed = false;
    if picker_needed && !inventory.iter().any(|tab| is_picker_key(&tab.key)) {
        renderer.create_picker_tab().await?;
        changed = true;
    }
    for tab in &inventory {
        if !is_picker_key(&tab.key) && !expected.contains(tab.key.as_str()) {
            renderer.close_tab(tab.id).await?;
            changed = true;
        }
    }
    for (session, key) in &sessions {
        if !inventory.iter().any(|tab| tab.key == *key)
            && !desktop
                .state
                .stopped
                .iter()
                .any(|stopped| stopped == session.as_ref())
        {
            renderer
                .create_session_tab(key, session, &desktop.tab_title(session))
                .await?;
            changed = true;
        }
    }
    if changed {
        inventory = renderer.tabs().await?;
    }
    let order: Vec<u64> = sessions
        .iter()
        .filter_map(|(_, key)| {
            inventory
                .iter()
                .find(|tab| tab.key == *key)
                .map(|tab| tab.id)
        })
        .chain(
            inventory
                .iter()
                .filter(|tab| is_picker_key(&tab.key))
                .map(|tab| tab.id),
        )
        .collect();
    for (position, id) in order.into_iter().enumerate() {
        if let Some(index) = inventory.iter().position(|tab| tab.id == id)
            && index != position
        {
            renderer.move_tab(id, u32::try_from(position)?).await?;
            inventory[position..=index].rotate_right(1);
        }
    }
    Ok(())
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
