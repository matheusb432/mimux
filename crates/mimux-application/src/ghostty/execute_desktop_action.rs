use std::time::Instant;

use mimux_models::{
    HostSession, ProfileId, RemoteHost, SessionName,
    ghostty::{ActivationToken, PreviewOwner},
};
use mimux_wire::ghostty::Action;

use super::{
    Desktop, change_desktop_profile, close_desktop_session,
    focus_desktop::{self, FocusDesktop},
    kill_desktop_session, open_desktop_session,
    ports::{DesktopClient, DesktopRenderer, DesktopSettings},
    preview_desktop_appearance::{self, PreviewDesktopAppearance},
    restore_desktop_appearance::{self, RestoreDesktopAppearance},
    save_desktop_appearance, save_desktop_shaders,
};

pub struct ExecuteDesktopAction {
    pub action: Action,
    pub now: Instant,
}

#[cqrsy::command]
pub async fn execute(
    command: ExecuteDesktopAction,
    desktop: &mut Desktop,
    client: &mut impl DesktopClient,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    match command.action {
        Action::State => {}
        Action::Refresh => {
            client.reconnect().await?;
            client.refresh_remote_hosts().await?;
            desktop.catalog = client.catalog(desktop.profile_id).await?;
        }
        Action::Focus { activation_token } => {
            let activation_token = activation_token.map(ActivationToken::try_new).transpose()?;
            focus_desktop::execute(FocusDesktop::Window(activation_token), desktop, renderer)
                .await?;
        }
        Action::Profile { profile } => {
            return change_desktop_profile::execute(
                ProfileId::try_new(profile)?,
                desktop,
                client,
                settings,
            )
            .await;
        }
        Action::Open { session, host } => {
            open_desktop_session::execute(
                decode_host_session(host, session)?,
                desktop,
                client,
                renderer,
            )
            .await?;
        }
        Action::Close { session, host } => {
            close_desktop_session::execute(
                decode_host_session(host, session)?,
                desktop,
                client,
                renderer,
            )
            .await?;
        }
        Action::Kill { session, host } => {
            kill_desktop_session::execute(
                decode_host_session(host, session)?,
                desktop,
                client,
                renderer,
            )
            .await?;
        }
        Action::Preview { appearance, owner } => {
            preview_desktop_appearance::execute(
                PreviewDesktopAppearance {
                    appearance,
                    owner: PreviewOwner::try_new(owner)?,
                    now: command.now,
                },
                desktop,
                renderer,
                settings,
            )
            .await?;
        }
        Action::Save { owner } => {
            save_desktop_appearance::execute(&PreviewOwner::try_new(owner)?, desktop, settings)?;
        }
        Action::SaveShaders { owner } => {
            save_desktop_shaders::execute(&PreviewOwner::try_new(owner)?, desktop, settings)?;
        }
        Action::Revert { owner } => {
            desktop.require_preview_owner(&PreviewOwner::try_new(owner)?)?;
            restore_desktop_appearance::execute(
                RestoreDesktopAppearance::Reload,
                desktop,
                renderer,
                settings,
            )
            .await?;
        }
    }
    Ok(())
}

fn decode_session_name(raw: String) -> anyhow::Result<SessionName> {
    let session = SessionName::try_new(raw)?;
    Ok(session)
}

fn decode_host_session(host: Option<String>, session: String) -> anyhow::Result<HostSession> {
    let session = decode_session_name(session)?;
    Ok(match host {
        Some(host) => HostSession::remote(RemoteHost::try_new(host)?, session),
        None => HostSession::local(session),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use mimux_wire::ghostty::Action;

    use super::ExecuteDesktopAction;
    use crate::ghostty::{execute_desktop_action, test_support::fixture};

    #[tokio::test]
    async fn focus_raises_the_window_with_the_launcher_token_and_keeps_its_tabs()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        for activation_token in [Some("launcher-token".to_owned()), None] {
            execute_desktop_action::execute(
                ExecuteDesktopAction {
                    action: Action::Focus { activation_token },
                    now: Instant::now(),
                },
                &mut fixture.desktop,
                &mut fixture.client,
                &fixture.renderer,
                &fixture.settings,
            )
            .await?;
        }
        assert_eq!(
            *fixture.renderer.presented_tokens.lock().unwrap(),
            [Some("launcher-token".to_owned()), None]
        );
        assert_eq!(fixture.renderer.keys(), [""]);
        Ok(())
    }
}
