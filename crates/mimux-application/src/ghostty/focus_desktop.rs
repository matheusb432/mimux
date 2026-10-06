use mimux_models::{SessionName, ghostty::ActivationToken};

use super::{Desktop, is_picker_key, ports::DesktopRenderer};

pub enum FocusDesktop {
    Picker,
    Session(SessionName),
    Window(Option<ActivationToken>),
}

#[cqrsy::command]
pub async fn execute(
    command: FocusDesktop,
    desktop: &Desktop,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    match command {
        FocusDesktop::Picker => {
            let tabs = renderer.tabs().await?;
            if let Some(tab) = tabs.iter().find(|tab| is_picker_key(&tab.key)) {
                renderer.focus_tab(tab.id).await?;
            } else {
                renderer.create_picker_tab().await?;
            }
        }
        FocusDesktop::Session(session) => {
            let key = desktop.session_key(&session);
            let tabs = renderer.tabs().await?;
            if let Some(tab) = tabs.iter().find(|tab| tab.key == key) {
                renderer.focus_tab(tab.id).await?;
            }
        }
        FocusDesktop::Window(activation_token) => {
            renderer.present(activation_token.as_ref()).await?;
        }
    }
    Ok(())
}
