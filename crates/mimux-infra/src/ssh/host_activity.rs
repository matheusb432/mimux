//! A configured host's terminal activity, which its own Mimux streams through `ssh`.

use mimux_application::ports::terminal_activity_client::HostActivityClient;
use mimux_models::RemoteHost;

use super::{Ssh, activity_watch::SshActivityWatch};

/// One configured host's [`HostActivityClient`].
#[derive(Clone, Debug)]
pub struct SshHostActivity {
    ssh: Ssh,
    host: RemoteHost,
}

impl SshHostActivity {
    pub(super) const fn new(ssh: Ssh, host: RemoteHost) -> Self {
        Self { ssh, host }
    }
}

impl HostActivityClient for SshHostActivity {
    type Watch = SshActivityWatch;

    fn watch_activity(&self) -> anyhow::Result<SshActivityWatch> {
        self.ssh.watch_terminal_activity(&self.host)
    }
}
