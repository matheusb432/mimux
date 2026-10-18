use mimux_models::ghostty::Appearance;
use mimux_wire::ghostty::{Action, State};

use super::ports::DesktopController;

pub enum SaveScope {
    Appearance,
    Shaders,
}

pub struct SaveDesktopDraft {
    pub appearance: Appearance,
    pub owner: u32,
    pub scope: SaveScope,
}

#[cqrsy::command]
pub async fn execute(
    command: SaveDesktopDraft,
    controller: &impl DesktopController,
) -> anyhow::Result<State> {
    controller
        .execute(Action::Preview {
            appearance: command.appearance,
            owner: command.owner,
        })
        .await?;
    let action = match command.scope {
        SaveScope::Appearance => Action::Save {
            owner: command.owner,
        },
        SaveScope::Shaders => Action::SaveShaders {
            owner: command.owner,
        },
    };
    controller.execute(action).await
}
