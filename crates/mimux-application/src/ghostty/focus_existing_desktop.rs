use mimux_models::ghostty::ActivationToken;
use mimux_wire::ghostty::{Action, State};

use super::{
    ports::{DesktopClient, DesktopController},
    select_desktop_profile::{self, SelectDesktopProfile},
};

pub struct FocusExistingDesktop {
    pub requested_profile: Option<String>,
    pub activation_token: Option<ActivationToken>,
}

/// Raises a running desktop on its current tab, switching profile first when one is requested.
#[cqrsy::command]
pub async fn execute(
    command: FocusExistingDesktop,
    client: &impl DesktopClient,
    controller: &impl DesktopController,
) -> anyhow::Result<State> {
    let requested = command.requested_profile;
    if requested.is_some() {
        let selected = select_desktop_profile::execute(
            SelectDesktopProfile {
                requested,
                remembered: None,
            },
            client,
        )
        .await?;
        controller
            .execute(Action::Profile {
                profile: *selected.as_ref(),
            })
            .await?;
    }
    controller
        .execute(Action::Focus {
            activation_token: command.activation_token.map(ActivationToken::into_inner),
        })
        .await
}
