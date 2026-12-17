//! Opens links Ctrl+clicked on herdr-core tabs and tabs on other hosts on this machine, through
//! [the shared opener](mimux_client::local_server::open_link), as the bindings `mimux tmux config`
//! prints open them on tmux tabs. On this machine's tabs relative paths resolve against the folder
//! of the terminal the tab shows, its session's or, while Alt+w shows it, its scratch companion's,
//! as the server lists its panes; on another host's tabs only web links open, since paths name
//! that host's files.

use mimux_client::{
    MimuxClient,
    local_server::{
        self,
        open_link::{
            LinkOpenerChoice, LinkOpening, OpenLinkSettingReadError, OpenerErrorOutput,
            open_link_with_environment,
        },
    },
};
use mimux_models::{
    HostSession,
    files::AbsolutePath,
    terminal::{LinkClick, LinkClickOrigin},
};
use mimux_wire::terminal::AttachedTerminal;

use crate::pane_folder::{ShownTerminal, shown_pane_folder};

#[derive(Clone)]
pub struct LinkOpener {
    client: MimuxClient,
}

impl LinkOpener {
    /// Asks `client`'s server for terminal folders.
    #[must_use]
    pub const fn new(client: MimuxClient) -> Self {
        Self { client }
    }

    /// Opens `click`, made in a tab showing `attached` of `session`, through the opener
    /// `gui.open_link` in Mimux's configuration chooses at the click, and logs a failure, beside
    /// the opener's own error output; without the terminal's folder, relative paths resolve
    /// against this process's.
    pub async fn open(&self, session: &HostSession, attached: AttachedTerminal, click: LinkClick) {
        let origin = if session.host().is_some() {
            LinkClickOrigin::OtherHost
        } else {
            let shown = ShownTerminal {
                session: session.clone(),
                attached,
            };
            LinkClickOrigin::ThisMachine {
                folder: self.folder(&shown).await,
            }
        };
        let choice = match tokio::task::spawn_blocking(configured_choice).await {
            Ok(Ok(choice)) => choice,
            Ok(Err(error)) => {
                tracing::warn!(%error, session = %session.key(), "a Ctrl+clicked link stays closed");
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "reading the link opener setting stopped");
                return;
            }
        };
        match open_link_with_environment(
            &choice,
            &click,
            &origin,
            OpenerErrorOutput::Inherited,
            crate::gdk_environment::restore_child_environment,
        )
        .await
        {
            Ok(LinkOpening::Opened | LinkOpening::NothingToOpen) => {}
            Ok(LinkOpening::LeftRunning) => tracing::info!(
                session = %session.key(),
                "the opener of a Ctrl+clicked link still runs, so it was left running"
            ),
            Err(error) => {
                tracing::warn!(%error, session = %session.key(), "opening a Ctrl+clicked link failed");
            }
        }
    }

    async fn folder(&self, shown: &ShownTerminal) -> Option<AbsolutePath> {
        shown_pane_folder(&self.client, shown)
            .await
            .inspect_err(|error| {
                tracing::warn!(
                    %error,
                    session = %shown.session.key(),
                    "listing panes for a Ctrl+clicked link's folder failed"
                );
            })
            .ok()
            .flatten()
    }
}

/// The opener Mimux's configuration chooses now, so a change applies to the next click.
fn configured_choice() -> Result<LinkOpenerChoice, OpenLinkSettingReadError> {
    LinkOpenerChoice::read(&local_server::configuration_path()?)
}
