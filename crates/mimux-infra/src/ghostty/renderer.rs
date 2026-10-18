use mimux_application::ghostty::ports::{DesktopRenderer, NativeTab, NativeTabUpdate};
use mimux_models::{HostSession, ghostty::ActivationToken};

use super::{
    control::{self, GhosttyProxy},
    settings::GhosttyExecutable,
};

pub struct GhosttyRenderer {
    proxy: GhosttyProxy<'static>,
    port: u16,
    executable: GhosttyExecutable,
}

impl GhosttyRenderer {
    pub(super) const fn new(
        proxy: GhosttyProxy<'static>,
        port: u16,
        executable: GhosttyExecutable,
    ) -> Self {
        Self {
            proxy,
            port,
            executable,
        }
    }

    #[must_use]
    pub const fn proxy(&self) -> &GhosttyProxy<'static> {
        &self.proxy
    }
}

impl DesktopRenderer for GhosttyRenderer {
    async fn tabs(&self) -> anyhow::Result<Vec<NativeTab>> {
        let (version, tabs) = self.proxy.list_tabs().await?;
        control::require_protocol(version)?;
        Ok(tabs
            .into_iter()
            .map(|(id, key, title)| NativeTab { id, key, title })
            .collect())
    }

    async fn update_tabs(&self, update: &NativeTabUpdate) -> anyhow::Result<()> {
        let create: Vec<_> = update
            .create
            .iter()
            .map(|tab| {
                (
                    tab.key.clone(),
                    session_command(&self.executable, self.port, &tab.session),
                    tab.title.clone(),
                    false,
                )
            })
            .collect();
        self.proxy
            .update_tabs(&update.close, &create, &update.order)
            .await?;
        Ok(())
    }

    async fn create_picker_tab(&self) -> anyhow::Result<()> {
        self.proxy
            .create_tab(
                "settings",
                &[
                    self.executable.as_str().to_owned(),
                    "--port".to_owned(),
                    self.port.to_string(),
                    "ghostty".to_owned(),
                    "settings".to_owned(),
                ],
                "Mimux",
                true,
            )
            .await?;
        Ok(())
    }

    async fn close_tab(&self, id: u64) -> anyhow::Result<()> {
        self.proxy.close_tab(id).await?;
        Ok(())
    }

    async fn focus_tab(&self, id: u64) -> anyhow::Result<()> {
        self.proxy.focus_tab(id).await?;
        Ok(())
    }

    async fn present(&self, activation_token: Option<&ActivationToken>) -> anyhow::Result<()> {
        self.proxy
            .present(activation_token.map_or("", |token| token.as_ref()))
            .await?;
        Ok(())
    }

    async fn set_tab_title(&self, id: u64, title: &str) -> anyhow::Result<()> {
        self.proxy.set_tab_title(id, title).await?;
        Ok(())
    }

    async fn reload(&self) -> anyhow::Result<()> {
        self.proxy.reload().await?;
        Ok(())
    }
}

/// Attaches this machine's sessions through the server's terminal stream and remote ones over
/// SSH, without tmux on this machine.
fn session_command(
    executable: &GhosttyExecutable,
    port: u16,
    session: &HostSession,
) -> Vec<String> {
    let mut command = vec![
        executable.as_str().to_owned(),
        "--port".to_owned(),
        port.to_string(),
    ];
    match session.host() {
        Some(host) => command.extend([
            "ghostty".to_owned(),
            "remote-attach".to_owned(),
            host.to_string(),
            session.name().to_string(),
        ]),
        None => command.extend([
            "terminal".to_owned(),
            "attach".to_owned(),
            session.name().to_string(),
            "--managed".to_owned(),
        ]),
    }
    command
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHost, SessionName};

    use super::*;

    #[test]
    fn local_tabs_attach_through_the_server_and_remote_tabs_over_ssh() {
        let executable = GhosttyExecutable::try_new("/bin/mimux".to_owned()).unwrap();
        let name = SessionName::try_new("alpha-2".to_owned()).unwrap();
        assert_eq!(
            session_command(&executable, 4848, &HostSession::local(name.clone())),
            [
                "/bin/mimux",
                "--port",
                "4848",
                "terminal",
                "attach",
                "alpha-2",
                "--managed"
            ]
        );
        let host = RemoteHost::try_new("notebook".to_owned()).unwrap();
        assert_eq!(
            session_command(&executable, 4848, &HostSession::remote(host, name)),
            [
                "/bin/mimux",
                "--port",
                "4848",
                "ghostty",
                "remote-attach",
                "notebook",
                "alpha-2"
            ]
        );
    }
}
