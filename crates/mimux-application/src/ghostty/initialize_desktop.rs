use std::collections::HashMap;

use mimux_models::{TerminalTabTitleMode, ghostty::InheritedAppearance};
use mimux_wire::ghostty::State;

use super::{
    Desktop, get_desktop_catalog,
    ports::{DesktopClient, DesktopSettings},
    require_desktop_shader, require_tmux,
    select_desktop_profile::{self, SelectDesktopProfile},
};

pub struct InitializeDesktop {
    pub requested_profile: Option<String>,
    pub inherited: InheritedAppearance,
}

#[cqrsy::command]
pub async fn execute(
    command: InitializeDesktop,
    client: &impl DesktopClient,
    settings: &impl DesktopSettings,
) -> anyhow::Result<Desktop> {
    require_tmux::execute((), client).await?;
    let mut saved = settings.load()?;
    require_desktop_shader::execute(&saved.appearance, settings)?;
    let selected = select_desktop_profile::execute(
        SelectDesktopProfile {
            requested: command.requested_profile,
            remembered: saved.profile,
        },
        client,
    )
    .await?;
    let catalog = get_desktop_catalog::execute(selected, client).await?;
    saved.profile = Some(*selected.as_ref());
    settings.save(&saved)?;
    settings.write_config(&saved.appearance)?;
    Ok(Desktop {
        profile_id: selected,
        generation: 1,
        state: State {
            schema_version: 1,
            profile: *selected.as_ref(),
            catalog,
            tabs: Vec::new(),
            stopped: Vec::new(),
            connected: false,
            message: "Connecting…".to_owned(),
            appearance: saved.appearance.clone(),
            inherited: command.inherited,
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::default(),
        },
        saved,
        preview_deadline: None,
        restoring_tabs: true,
        session_titles: HashMap::new(),
        tab_generations: HashMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle};

    use crate::ghostty::{
        initialize_desktop::{self, InitializeDesktop},
        ports::DesktopSettings,
        test_support::{Client, Settings, inherited},
    };

    #[tokio::test]
    async fn unsupported_lifecycle_does_not_persist_desktop_selection() -> anyhow::Result<()> {
        let settings = Settings::new();
        let mut client = Client::new();
        for lifecycle in [
            TerminalShellLifecycle::Shell,
            TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Zellij),
        ] {
            client.lifecycle = lifecycle;
            assert!(
                initialize_desktop::execute(
                    InitializeDesktop {
                        requested_profile: None,
                        inherited: inherited(),
                    },
                    &client,
                    &settings
                )
                .await
                .is_err()
            );
            assert_eq!(settings.load()?.profile, None);
        }
        Ok(())
    }
}
