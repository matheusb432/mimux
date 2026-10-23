//! The desktop task: follows the selected profile's saved tabs and drives the window through
//! [`ShellCommand`]s in-process, where the Ghostty desktop used D-Bus.
//!
//! [`DesktopTask::start`] connects and selects the profile before the window opens, so startup
//! failures print like other launch errors. [`DesktopTask::run`] then answers [`ShellEvent`]s and
//! server updates on the caller's Tokio runtime until the window closes. A failed request leaves
//! its message in the window's [`DesktopStatus`] and the desktop carries on.

pub(crate) mod client;
pub(crate) mod renderer;
pub(crate) mod server_updates;
pub(crate) mod settings;

use std::{path::PathBuf, time::Duration};

use anyhow::Context as _;
use mimux_application::ghostty::{
    Desktop, DesktopEvent, apply_desktop_event, change_desktop_profile,
    execute_desktop_action::{self, ExecuteDesktopAction},
    initialize_desktop::{self, InitializeDesktop},
    kill_desktop_session, open_available_desktop_session, open_desktop_session,
    select_desktop_profile::{self, SelectDesktopProfile},
};
use mimux_models::{
    ProfileId, RemoteHost, SessionName, connections::ConfiguredServerPort,
    ghostty::InheritedAppearance, terminal_activity::TerminalActivitySnapshot,
    terminal_catalog::TerminalCatalog,
};
use mimux_wire::ghostty::{Action, State};
use tokio::sync::{mpsc, watch};

use self::{
    client::RpcDesktopClient,
    renderer::ShellRenderer,
    server_updates::{Interests, ServerUpdate, follow_server_updates},
    settings::DesktopSettingsFile,
};
use crate::{
    server_access::ServerAccess,
    window_shell::{
        DesktopStatus, ProfileChoice, ShellCommand, ShellEvent,
        palette::{PaletteOutcome, PaletteReply, PaletteRequest, PaletteRequestKind},
    },
};

/// Server updates waiting for the desktop; a full queue holds the streams back.
const UPDATE_CAPACITY: usize = 16;
/// How long a stopping desktop lets its streams close before abandoning them.
const UPDATES_STOP_TIMEOUT: Duration = Duration::from_secs(1);

/// What the desktop needs from the composition root.
pub struct DesktopOptions {
    pub access: ServerAccess,
    pub port: ConfiguredServerPort,
    /// A profile name or id from `--profile`; without one, the remembered profile, then the
    /// server's active profile.
    pub profile: Option<String>,
    /// Mimux's configuration file; the desktop keeps its settings beside it under `gui/<port>/`.
    pub configuration: PathBuf,
}

/// An initialized desktop, ready to drive its window.
pub struct DesktopTask {
    access: ServerAccess,
    client: RpcDesktopClient,
    settings: DesktopSettingsFile,
    desktop: Desktop,
}

impl DesktopTask {
    /// Connects, checks the terminal lifecycle, selects the profile, and reads its catalog.
    pub async fn start(options: DesktopOptions) -> anyhow::Result<Self> {
        let DesktopOptions {
            access,
            port,
            profile,
            configuration,
        } = options;
        let client = RpcDesktopClient::connect(access.clone())
            .await
            .with_context(|| format!("connecting to the Mimux server on port {port}"))?;
        let settings = DesktopSettingsFile::new(&configuration, port);
        let desktop = initialize_desktop::execute(
            InitializeDesktop {
                requested_profile: profile,
                inherited: inherited_appearance(),
            },
            &client,
            &settings,
        )
        .await?;
        Ok(Self {
            access,
            client,
            settings,
            desktop,
        })
    }

    /// Runs until the window reports [`ShellEvent::WindowClosing`] or drops its event sender,
    /// leaving saved tabs as they are. `commands` reaches the window shell on the GTK main thread.
    pub async fn run(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        mut events: mpsc::UnboundedReceiver<ShellEvent>,
    ) -> anyhow::Result<()> {
        let renderer = ShellRenderer::new(commands);
        let mut viewed: Option<SessionName> = None;
        let (subscription, subscription_interest) = watch::channel(self.desktop.subscription());
        let (activity, activity_interest) =
            watch::channel(self.desktop.activity_subscriptions(None));
        let (updates_sender, mut updates) = mpsc::channel(UPDATE_CAPACITY);
        let mut follower = tokio::spawn(follow_server_updates(
            self.access.clone(),
            Interests {
                subscription: Some(subscription_interest),
                activity: activity_interest,
            },
            updates_sender,
        ));
        let mut published: Option<DesktopStatus> = None;
        let mut catalog_published: Option<TerminalCatalog> = None;
        let mut reply: Option<PaletteReply> = None;
        loop {
            let status = desktop_status(&self.desktop.state());
            if published.as_ref() != Some(&status)
                && renderer.notify(ShellCommand::Status(status.clone())).await
            {
                published = Some(status);
            }
            let catalog = self.desktop.catalog();
            if catalog_published.as_ref() != Some(catalog)
                && renderer
                    .notify(ShellCommand::Catalog(catalog.clone()))
                    .await
            {
                catalog_published = Some(catalog.clone());
            }
            // After the catalog, so the palette lists what its request changed.
            if let Some(reply) = reply.take() {
                renderer.notify(ShellCommand::Palette(reply)).await;
            }
            let input = tokio::select! {
                event = events.recv() => Input::Window(event),
                Some(update) = updates.recv() => Input::Server(update),
            };
            let result = match input {
                Input::Window(None | Some(ShellEvent::WindowClosing)) => break,
                Input::Window(Some(ShellEvent::Viewed(session))) => {
                    viewed = session;
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Closed { key, reason })) => {
                    self.apply(DesktopEvent::Closed { key, reason }, &renderer)
                        .await
                }
                Input::Window(Some(ShellEvent::NewTab)) => {
                    self.apply(DesktopEvent::NewTab, &renderer).await
                }
                Input::Window(Some(ShellEvent::Open(session))) => {
                    open_desktop_session::execute(
                        session,
                        &mut self.desktop,
                        &self.client,
                        &renderer,
                    )
                    .await
                }
                Input::Window(Some(ShellEvent::SelectProfile(profile))) => {
                    self.select_profile(profile).await
                }
                // The session window's palette starts sessions in projects only.
                Input::Window(Some(ShellEvent::StartScratch(_))) => Ok(()),
                Input::Window(Some(ShellEvent::Palette(request))) => {
                    reply = Some(self.answer_palette(request, &renderer).await);
                    Ok(())
                }
                Input::Server(update) => self.follow(update, &renderer).await,
            };
            self.report(result);
            replace_if_changed(&subscription, self.desktop.subscription());
            replace_if_changed(
                &activity,
                self.desktop.activity_subscriptions(viewed.as_ref()),
            );
        }
        drop(updates);
        if tokio::time::timeout(UPDATES_STOP_TIMEOUT, &mut follower)
            .await
            .is_err()
        {
            follower.abort();
        }
        Ok(())
    }

    async fn apply(&mut self, event: DesktopEvent, renderer: &ShellRenderer) -> anyhow::Result<()> {
        apply_desktop_event::execute(
            event,
            &mut self.desktop,
            &mut self.client,
            renderer,
            &self.settings,
        )
        .await
    }

    async fn follow(
        &mut self,
        update: ServerUpdate,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match update {
            ServerUpdate::Desktop(event) => self.apply(event, renderer).await,
            ServerUpdate::Activity(snapshot) => {
                let titles = DesktopEvent::session_titles(&snapshot);
                // Attention keeps its last known state while activity is unavailable.
                if let TerminalActivitySnapshot::Known(activities) = snapshot {
                    renderer.notify(ShellCommand::Activity(activities)).await;
                }
                self.apply(titles, renderer).await
            }
        }
    }

    async fn select_profile(&mut self, profile: String) -> anyhow::Result<()> {
        let profile_id = select_desktop_profile::execute(
            SelectDesktopProfile {
                requested: Some(profile),
                remembered: None,
            },
            &self.client,
        )
        .await?;
        change_desktop_profile::execute(profile_id, &mut self.desktop, &self.client, &self.settings)
            .await
    }

    /// Runs a palette request; its failure goes back to the palette instead of the status.
    async fn answer_palette(
        &mut self,
        request: PaletteRequest,
        renderer: &ShellRenderer,
    ) -> PaletteReply {
        let done = |result: anyhow::Result<()>| result.map(|()| PaletteOutcome::Done);
        let outcome = match request.kind {
            PaletteRequestKind::Open(session) => done(
                open_desktop_session::execute(session, &mut self.desktop, &self.client, renderer)
                    .await,
            ),
            PaletteRequestKind::OpenAvailable(session) => done(
                open_available_desktop_session::execute(
                    session,
                    &mut self.desktop,
                    &self.client,
                    renderer,
                )
                .await,
            ),
            PaletteRequestKind::Kill(session) => done(
                kill_desktop_session::execute(session, &mut self.desktop, &self.client, renderer)
                    .await,
            ),
            PaletteRequestKind::LoadProfileProjects(profile_id) => self
                .client
                .profile_projects(profile_id)
                .await
                .map(PaletteOutcome::ProfileProjects),
            PaletteRequestKind::SaveProfileProjects(update) => {
                match self.client.update_profile_projects(&update).await {
                    // The sessions follow the new members, as after the Ghostty picker's save.
                    Ok(()) => done(
                        execute_desktop_action::execute(
                            ExecuteDesktopAction {
                                action: Action::Refresh,
                                now: std::time::Instant::now(),
                            },
                            &mut self.desktop,
                            &mut self.client,
                            renderer,
                            &self.settings,
                        )
                        .await
                        .context("saved the projects, but the sessions did not refresh"),
                    ),
                    Err(error) => Err(error),
                }
            }
        };
        PaletteReply {
            id: request.id,
            outcome: outcome.unwrap_or_else(|error| PaletteOutcome::Failed(format!("{error:#}"))),
        }
    }

    fn report(&mut self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            self.desktop.report_error(&error);
        }
    }
}

/// What the desktop waits on: the window's events, `None` once it dropped their sender, and the
/// server's updates.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
}

/// An unconfigured Ghostty's appearance. The window has no appearance settings yet, so nothing
/// reads what the desktop inherits.
fn inherited_appearance() -> InheritedAppearance {
    InheritedAppearance {
        font: None,
        font_size_points: 12,
        theme: None,
        padding_pixels: 2,
        opacity_percent: 100,
        shader_names: Vec::new(),
        animate: true,
    }
}

fn replace_if_changed<T: PartialEq>(sender: &watch::Sender<T>, next: T) {
    sender.send_if_modified(|current| {
        let changed = *current != next;
        if changed {
            *current = next;
        }
        changed
    });
}

/// The window header's view of the desktop's state.
fn desktop_status(state: &State) -> DesktopStatus {
    DesktopStatus {
        profiles: state
            .catalog
            .profiles
            .iter()
            .filter_map(|profile| {
                Some(ProfileChoice {
                    id: ProfileId::try_new(profile.id).ok()?,
                    name: profile.name.clone(),
                })
            })
            .collect(),
        profile_id: ProfileId::try_new(state.profile).ok(),
        connected: state.connected,
        message: state.message.clone(),
        offline_hosts: state
            .offline_hosts
            .iter()
            .filter_map(|offline| RemoteHost::try_new(offline.host.clone()).ok())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{TerminalTabTitleMode, ghostty::Appearance};
    use mimux_wire::ghostty::{Catalog, OfflineHost, ProfileEntry};

    use super::*;

    #[test]
    fn status_names_the_selected_profile_and_offline_hosts() {
        let profile = |id: i64, name: &str| ProfileEntry {
            id,
            name: name.to_owned(),
            color: String::new(),
        };
        let state = State {
            schema_version: 1,
            profile: 2,
            catalog: Catalog {
                profiles: vec![profile(1, "Work"), profile(2, "Phone")],
                sessions: Vec::new(),
            },
            tabs: Vec::new(),
            stopped: Vec::new(),
            connected: true,
            message: "Synced".to_owned(),
            appearance: Appearance::default(),
            inherited: inherited_appearance(),
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::default(),
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: vec![OfflineHost {
                host: "notebook".to_owned(),
                reason: "host unreachable".to_owned(),
            }],
        };

        let status = desktop_status(&state);

        assert_eq!(status.profiles.len(), 2);
        assert_eq!(status.profile_name(), Some("Phone"));
        assert!(status.connected);
        assert_eq!(status.message, "Synced");
        assert_eq!(
            status.offline_hosts,
            [RemoteHost::try_new("notebook".to_owned()).unwrap()]
        );
    }
}
