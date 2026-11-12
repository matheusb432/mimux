use mimux_models::{HostSession, ProfileId};

use super::{
    Desktop, change_desktop_profile, close_desktop_session, kill_desktop_session,
    open_desktop_session,
    ports::{DesktopClient, DesktopRenderer, DesktopSettings},
};

/// What a settings picker asks of the desktop's profile and sessions; the native controller
/// answers appearance requests itself.
pub enum ExecuteDesktopAction {
    /// Reconnects and reads the selected profile's catalog and the other hosts again.
    Refresh,
    Profile(ProfileId),
    Open(HostSession),
    Close(HostSession),
    Kill(HostSession),
}

#[cqrsy::command]
pub async fn execute(
    command: ExecuteDesktopAction,
    desktop: &mut Desktop,
    client: &mut impl DesktopClient,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    match command {
        ExecuteDesktopAction::Refresh => {
            client.reconnect().await?;
            client.refresh_remote_hosts().await?;
            desktop.catalog = client.catalog(desktop.profile_id).await?;
        }
        ExecuteDesktopAction::Profile(profile) => {
            change_desktop_profile::execute(profile, desktop, client, settings).await?;
        }
        ExecuteDesktopAction::Open(session) => {
            open_desktop_session::execute(
                open_desktop_session::OpenDesktopSession::new(session),
                desktop,
                client,
                renderer,
            )
            .await?;
        }
        ExecuteDesktopAction::Close(session) => {
            close_desktop_session::execute(session, desktop, client, renderer).await?;
        }
        ExecuteDesktopAction::Kill(session) => {
            kill_desktop_session::execute(session, desktop, client, renderer).await?;
        }
    }
    Ok(())
}
