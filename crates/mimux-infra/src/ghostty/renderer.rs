use mimux_application::ghostty::ports::{DesktopRenderer, NativeTab};
use mimux_models::{SessionName, ghostty::ActivationToken};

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

    async fn create_session_tab(
        &self,
        key: &str,
        session: &SessionName,
        title: &str,
    ) -> anyhow::Result<()> {
        self.proxy
            .create_tab(
                key,
                &[
                    self.executable.as_str().to_owned(),
                    "--port".to_owned(),
                    self.port.to_string(),
                    "terminal".to_owned(),
                    "attach".to_owned(),
                    session.to_string(),
                    "--managed".to_owned(),
                ],
                title,
                false,
            )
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

    async fn move_tab(&self, id: u64, position: u32) -> anyhow::Result<()> {
        self.proxy.move_tab(id, position).await?;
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
