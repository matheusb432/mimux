use std::collections::HashMap;

use mimux_models::{RemoteHost, TerminalTabTitleMode, ghostty::InheritedAppearance};

use super::{
    Desktop, DesktopTabs, RemoteHostState, RemoteHostStatus, get_desktop_catalog,
    ports::{DesktopClient, DesktopSettings},
    require_desktop_shader, require_tmux,
    select_desktop_profile::{self, SelectDesktopProfile},
};

pub struct InitializeDesktop {
    pub requested_profile: Option<String>,
    pub inherited: InheritedAppearance,
    /// SSH hosts whose sessions the desktop lists, each once.
    pub hosts: Vec<RemoteHost>,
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
    let catalog = get_desktop_catalog::execute((), client).await?;
    saved.profile = Some(*selected.as_ref());
    settings.save(&saved)?;
    settings.write_config(&saved.appearance)?;
    Ok(Desktop {
        profile_id: selected,
        generation: 1,
        catalog,
        tabs: DesktopTabs {
            profile_id: selected,
            entries: Vec::new(),
        },
        connected: false,
        message: "Connecting…".to_owned(),
        appearance: saved.appearance.clone(),
        inherited: command.inherited,
        previewing: false,
        preview_owner: None,
        tab_title_mode: TerminalTabTitleMode::default(),
        saved,
        preview_deadline: None,
        restoring_tabs: true,
        session_titles: HashMap::new(),
        hosts: command
            .hosts
            .into_iter()
            .map(|host| RemoteHostState {
                host,
                sessions: Vec::new(),
                status: RemoteHostStatus::Pending,
            })
            .collect(),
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
                        hosts: Vec::new(),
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
