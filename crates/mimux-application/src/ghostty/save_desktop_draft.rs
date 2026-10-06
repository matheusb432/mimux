use mimux_models::ghostty::Appearance;
use mimux_wire::ghostty::{Action, State};

use super::ports::DesktopController;

pub struct SaveDesktopDraft {
    pub appearance: Appearance,
    pub owner: u32,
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
    controller
        .execute(Action::Save {
            owner: command.owner,
        })
        .await
}
