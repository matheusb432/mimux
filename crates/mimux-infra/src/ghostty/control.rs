use std::time::Duration;

use anyhow::Context as _;
use zbus::proxy;

use super::controller;

/// Matches the control protocol version the patched renderer reports from `ListTabs`.
pub(super) const PROTOCOL_VERSION: u32 = 7;

pub(super) fn name(port: u16) -> String {
    format!("io.github.mimux.Ghostty.p{port}")
}

#[proxy(
    interface = "io.github.mimux.Ghostty1",
    default_path = "/io/github/mimux/Ghostty"
)]
pub trait Ghostty {
    fn list_tabs(&self) -> zbus::Result<(u32, Vec<(u64, String, String)>)>;
    fn update_tabs(
        &self,
        close: &[u64],
        create: &[(String, Vec<String>, String, bool)],
        order: &[String],
    ) -> zbus::Result<()>;
    fn create_tab(
        &self,
        key: &str,
        arguments: &[String],
        title: &str,
        select: bool,
    ) -> zbus::Result<u64>;
    fn close_tab(&self, id: u64) -> zbus::Result<bool>;
    fn focus_tab(&self, id: u64) -> zbus::Result<bool>;
    fn present(&self, token: &str) -> zbus::Result<()>;
    fn reload(&self) -> zbus::Result<()>;
    fn move_tab(&self, id: u64, position: u32) -> zbus::Result<bool>;
    fn set_tab_title(&self, id: u64, title: &str) -> zbus::Result<bool>;
    fn quit(&self) -> zbus::Result<()>;
    #[zbus(signal)]
    fn tab_closed(&self, id: u64, key: String, reason: String) -> zbus::Result<()>;
    #[zbus(signal)]
    fn window_closing(&self) -> zbus::Result<()>;
    #[zbus(signal)]
    fn new_tab_requested(&self) -> zbus::Result<()>;
}

pub(super) async fn connect(
    bus: &zbus::Connection,
    port: u16,
) -> zbus::Result<GhosttyProxy<'static>> {
    GhosttyProxy::builder(bus)
        .destination(name(port))?
        .build()
        .await
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopOutcome {
    Stopped,
    NotRunning,
}

pub async fn stop(port: u16) -> anyhow::Result<StopOutcome> {
    tokio::time::timeout(Duration::from_secs(10), stop_until_exited(port))
        .await
        .context("timed out waiting for the Ghostty desktop to stop")?
}

pub(super) fn require_protocol(version: u32) -> anyhow::Result<()> {
    anyhow::ensure!(
        version == PROTOCOL_VERSION,
        "mimux's ghostty is outdated; run `mimux ghostty setup`"
    );
    Ok(())
}

async fn stop_until_exited(port: u16) -> anyhow::Result<StopOutcome> {
    let bus = zbus::Connection::session()
        .await
        .context("connecting to the desktop session bus")?;
    let names = zbus::fdo::DBusProxy::new(&bus).await?;
    let renderer_name: zbus::names::BusName<'_> = name(port).try_into()?;
    let companion_name: zbus::names::BusName<'_> = controller::name(port).try_into()?;
    let ghostty = connect(&bus, port).await?;
    let mut quit_sent = false;
    let mut outcome = StopOutcome::NotRunning;
    loop {
        let renderer_running = names.name_has_owner(renderer_name.clone()).await?;
        let companion_running = names.name_has_owner(companion_name.clone()).await?;
        if !renderer_running && !companion_running {
            return Ok(outcome);
        }
        outcome = StopOutcome::Stopped;
        if renderer_running && !quit_sent {
            // A concurrent window close may remove the renderer before it replies.
            if let Err(error) = ghostty.quit().await
                && names.name_has_owner(renderer_name.clone()).await?
            {
                return Err(error.into());
            }
            quit_sent = true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
