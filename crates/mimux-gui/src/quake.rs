//! The quake task: keeps the quake window's own sessions, grouped by machine and independent of
//! every profile's saved tabs, and drives its window shell through [`ShellCommand`]s as the
//! desktop task drives the session window.
//!
//! The quake remembers its sessions in `gui/<port>/quake.json`. At launch it restores those still
//! running and starts a scratch session on this machine when none remains. A session leaves the
//! quake when the user closes it or its terminal stops, whether the session ended or detached; a
//! running one can be attached again. The session picker lists the catalog of the quake's own
//! profile choice, which starts from the session window's remembered profile and then the
//! server's active one, and opening a session there saves no profile tab.

pub mod list;
pub mod sessions;
mod settings;

use std::{path::PathBuf, time::Duration};

use anyhow::Context as _;
use mimux_application::ghostty::{
    DesktopEvent,
    ports::{
        DesktopClient as _, DesktopRenderer as _, DesktopSettings as _, NativeSessionTab,
        NativeTabCloseReason, NativeTabProject, NativeTabUpdate,
    },
    require_tmux,
    select_desktop_profile::{self, SelectDesktopProfile},
};
use mimux_models::{
    HostSession, ProfileId, RemoteHost, RemoteHostListing, RemoteHostSessions, ScratchSessionBase,
    SessionName,
    connections::ConfiguredServerPort,
    terminal_activity::{TerminalActivitySnapshot, TerminalActivitySubscriptions},
    terminal_catalog::TerminalCatalog,
};
use tokio::sync::{mpsc, watch};

use self::{
    sessions::QuakeSessions,
    settings::{QuakeSettings, QuakeSettingsFile},
};
use crate::{
    desktop::{
        client::RpcDesktopClient,
        renderer::ShellRenderer,
        server_updates::{Interests, ServerUpdate, follow_server_updates},
        settings::DesktopSettingsFile,
        uploads,
    },
    server_access::ServerAccess,
    window_shell::{
        DesktopStatus, ProfileChoice, ShellCommand, ShellEvent,
        palette::{PaletteOutcome, PaletteReply, PaletteRequest, PaletteRequestKind},
    },
};

/// The quake names its scratch sessions `quake`, then `quake-1`, `quake-2`, and so on.
const SCRATCH_SESSION_BASE: &str = "quake";
/// Marks the quake's session tabs; every other tab is a picker.
const TAB_KEY_PREFIX: &str = "quake:";
/// Server updates waiting for the quake; a full queue holds the streams back.
const UPDATE_CAPACITY: usize = 16;
/// How long a stopping quake lets its streams close before abandoning them.
const UPDATES_STOP_TIMEOUT: Duration = Duration::from_secs(1);

/// What the quake needs from the composition root.
pub struct QuakeOptions {
    pub access: ServerAccess,
    pub port: ConfiguredServerPort,
    /// Mimux's configuration file; the quake keeps its state beside it under `gui/<port>/`.
    pub configuration: PathBuf,
}

/// A connected quake with its restored sessions, ready to drive its window.
pub struct QuakeTask {
    access: ServerAccess,
    client: RpcDesktopClient,
    settings: QuakeSettingsFile,
    base: ScratchSessionBase,
    profile_id: ProfileId,
    catalog: TerminalCatalog,
    sessions: QuakeSessions,
    local_sessions: Vec<SessionName>,
    connected: bool,
    /// Why the last request failed, or why the quake is reconnecting; empty otherwise.
    message: String,
}

impl QuakeTask {
    /// Connects, checks the terminal lifecycle, reads the catalog, and keeps the saved sessions
    /// that still run.
    pub async fn start(options: QuakeOptions) -> anyhow::Result<Self> {
        let QuakeOptions {
            access,
            port,
            configuration,
        } = options;
        let client = RpcDesktopClient::connect(access.clone())
            .await
            .with_context(|| format!("connecting to the Mimux server on port {port}"))?;
        require_tmux::execute((), &client).await?;
        let base =
            ScratchSessionBase::try_new(SessionName::try_new(SCRATCH_SESSION_BASE.to_owned())?)?;
        let settings = QuakeSettingsFile::new(&configuration, port);
        let saved = settings.load()?;
        // Until the quake picks a profile of its own, it lists the session window's first.
        let remembered = saved.profile.map(|profile| *profile.as_ref()).or_else(|| {
            DesktopSettingsFile::new(&configuration, port)
                .load()
                .ok()
                .and_then(|desktop| desktop.profile)
        });
        let profile_id = select_desktop_profile::execute(
            SelectDesktopProfile {
                requested: None,
                remembered,
            },
            &client,
        )
        .await?;
        let catalog = client.catalog(profile_id).await?;
        let local_sessions = client.local_sessions().await?;
        let restored = saved
            .sessions
            .into_iter()
            .filter(|session| still_runs(session, &local_sessions, &catalog.remote_hosts));
        let sessions = QuakeSessions::from_saved(restored, &configured_hosts(&catalog));
        let task = Self {
            access,
            client,
            settings,
            base,
            profile_id,
            catalog,
            sessions,
            local_sessions,
            connected: true,
            message: String::new(),
        };
        task.save()?;
        Ok(task)
    }

    /// Runs until the window reports [`ShellEvent::WindowClosing`] or drops its event sender,
    /// leaving every session running. `commands` reaches the window shell on the GTK main thread.
    pub async fn run(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        mut events: mpsc::UnboundedReceiver<ShellEvent>,
    ) -> anyhow::Result<()> {
        let upload_commands = commands.clone();
        let renderer = ShellRenderer::new(commands);
        let mut viewed: Option<HostSession> = None;
        let (activity, activity_interest) = watch::channel(self.activity_subscriptions(None));
        let (updates_sender, mut updates) = mpsc::channel(UPDATE_CAPACITY);
        let mut follower = tokio::spawn(follow_server_updates(
            self.access.clone(),
            Interests {
                subscription: None,
                activity: activity_interest,
                agents: true,
                usage: false,
                app_items: false,
            },
            updates_sender,
        ));
        let restored = self.restore(&renderer).await;
        self.report(restored);
        let mut status_published: Option<DesktopStatus> = None;
        let mut catalog_published: Option<TerminalCatalog> = None;
        let mut scratch_published: Option<Vec<HostSession>> = None;
        let mut reply: Option<PaletteReply> = None;
        loop {
            let status = self.status();
            if status_published.as_ref() != Some(&status)
                && renderer.notify(ShellCommand::Status(status.clone())).await
            {
                status_published = Some(status);
            }
            if catalog_published.as_ref() != Some(&self.catalog)
                && renderer
                    .notify(ShellCommand::Catalog(self.catalog.clone()))
                    .await
            {
                catalog_published = Some(self.catalog.clone());
            }
            let scratch = self.running_scratch_sessions();
            if scratch_published.as_ref() != Some(&scratch)
                && renderer
                    .notify(ShellCommand::ScratchSessions(scratch.clone()))
                    .await
            {
                scratch_published = Some(scratch);
            }
            // After the catalog, so the palette lists what its request changed.
            if let Some(reply) = reply.take() {
                renderer.notify(ShellCommand::Palette(reply)).await;
            }
            let input = tokio::select! {
                event = events.recv() => Input::Window(event),
                Some(update) = updates.recv() => Input::Server(update),
            };
            // A new request replaces the previous one's failure; uploads report in their own
            // status.
            if self.connected
                && matches!(&input, Input::Window(Some(event)) if !matches!(event, ShellEvent::Viewed(_) | ShellEvent::Upload(_)))
            {
                self.message.clear();
            }
            let result = match input {
                Input::Window(None | Some(ShellEvent::WindowClosing)) => break,
                Input::Window(Some(ShellEvent::Viewed(session))) => {
                    viewed = session;
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Closed { key, reason })) => {
                    self.closed(&key, reason, &renderer).await
                }
                Input::Window(Some(ShellEvent::NewTab)) => self.show_picker(&renderer).await,
                Input::Window(Some(ShellEvent::Open(session))) => {
                    self.open(session, &renderer).await
                }
                Input::Window(Some(ShellEvent::StartScratch(host))) => {
                    self.start_scratch(host.as_ref(), &renderer).await
                }
                Input::Window(Some(ShellEvent::SelectProfile(profile))) => {
                    self.select_profile(profile).await
                }
                // The quake shows no profile selector or Agents panel.
                Input::Window(Some(ShellEvent::SummarizeProfiles | ShellEvent::Agent(_))) => Ok(()),
                Input::Window(Some(ShellEvent::Palette(request))) => {
                    reply = Some(self.answer_palette(request, &renderer).await);
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Upload(request))) => {
                    uploads::answer(&self.access, request, &upload_commands);
                    Ok(())
                }
                Input::Server(update) => self.follow(update, &renderer).await,
            };
            self.report(result);
            replace_if_changed(&activity, self.activity_subscriptions(viewed.as_ref()));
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

    /// Shows the restored sessions, starting a scratch session on this machine when none ran,
    /// and replaces the startup picker with the first session, or the quake's own list.
    async fn restore(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let started = if self.sessions.as_slice().is_empty() {
            self.start_scratch_session(None).await.map(|_| ())
        } else {
            Ok(())
        };
        self.reconcile(renderer).await?;
        if let Some(first) = self.sessions.as_slice().first() {
            focus(first, renderer).await?;
        }
        close_pickers(renderer).await?;
        started
    }

    async fn closed(
        &mut self,
        key: &str,
        reason: NativeTabCloseReason,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let Some(session) = session_for_key(key) else {
            return Ok(());
        };
        if reason == NativeTabCloseReason::Controller {
            return Ok(());
        }
        if self.sessions.remove(&session) {
            self.save()?;
        }
        // A stopped terminal leaves its tab behind until the quake closes it.
        self.reconcile(renderer).await?;
        self.refresh_local_sessions().await
    }

    async fn show_picker(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        if let Err(error) = self.client.refresh_remote_hosts().await {
            self.report(Err(error));
        }
        self.refresh_catalog().await?;
        self.refresh_local_sessions().await?;
        let tabs = renderer.tabs().await?;
        match tabs.iter().find(|tab| !is_session_key(&tab.key)) {
            Some(picker) => renderer.focus_tab(picker.id).await,
            None => renderer.create_picker_tab().await,
        }
    }

    /// Shows `session` in the quake, adding it first, and closes the picker.
    async fn open(&mut self, session: HostSession, renderer: &ShellRenderer) -> anyhow::Result<()> {
        if self
            .sessions
            .add(session.clone(), &configured_hosts(&self.catalog))?
        {
            self.save()?;
        }
        self.reconcile(renderer).await?;
        focus(&session, renderer).await?;
        close_pickers(renderer).await
    }

    async fn start_scratch(
        &mut self,
        host: Option<&RemoteHost>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let session = self.start_scratch_session(host).await?;
        self.open(session, renderer).await?;
        self.refresh_local_sessions().await
    }

    /// Starts a scratch session and adds it to the quake, saved but not yet shown.
    async fn start_scratch_session(
        &mut self,
        host: Option<&RemoteHost>,
    ) -> anyhow::Result<HostSession> {
        let session = self
            .client
            .start_scratch_session(&self.base, host)
            .await
            .with_context(|| match host {
                Some(host) => format!("starting a session on {host}"),
                None => "starting a session on this machine".to_owned(),
            })?;
        self.sessions
            .add(session.clone(), &configured_hosts(&self.catalog))?;
        self.save()?;
        Ok(session)
    }

    async fn select_profile(&mut self, profile: String) -> anyhow::Result<()> {
        self.profile_id = select_desktop_profile::execute(
            SelectDesktopProfile {
                requested: Some(profile),
                remembered: None,
            },
            &self.client,
        )
        .await?;
        self.save()?;
        self.refresh_catalog().await
    }

    /// Runs a palette request; its failure goes back to the palette instead of the status.
    async fn answer_palette(
        &mut self,
        request: PaletteRequest,
        renderer: &ShellRenderer,
    ) -> PaletteReply {
        let done = |result: anyhow::Result<()>| result.map(|()| PaletteOutcome::Done);
        let outcome = match request.kind {
            // Opening adds no project to the profile, since the quake saves no profile tab.
            PaletteRequestKind::Open(session) | PaletteRequestKind::OpenAvailable(session) => {
                done(self.attach_or_start(session, renderer).await)
            }
            PaletteRequestKind::Kill(session) => done(self.kill(&session, renderer).await),
            PaletteRequestKind::LoadProfileProjects(profile_id) => self
                .client
                .profile_projects(profile_id)
                .await
                .map(PaletteOutcome::ProfileProjects),
            PaletteRequestKind::SaveProfileProjects(update) => {
                match self.client.update_profile_projects(&update).await {
                    Ok(()) => done(
                        self.refresh_catalog()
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

    /// Opens a catalog session, starting it in its project first when its machine does not run
    /// it; a remote one starts only once its host's latest listing shows it missing.
    async fn attach_or_start(
        &mut self,
        session: HostSession,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let catalog = self.client.catalog(self.profile_id).await?;
        let should_start = catalog
            .sessions
            .iter()
            .find(|entry| entry.session == session)
            .is_some_and(|entry| match session.host() {
                None => !entry.live,
                Some(host) => catalog
                    .remote_hosts
                    .iter()
                    .find(|state| &state.host == host)
                    .is_some_and(|state| state.listing.lists_as_ended(session.name())),
            });
        if should_start {
            self.client.ensure_session(&session).await?;
            self.refresh_catalog().await?;
        } else {
            self.catalog = catalog;
        }
        self.open(session, renderer).await?;
        self.refresh_local_sessions().await
    }

    async fn kill(
        &mut self,
        session: &HostSession,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        self.client.delete_session(session).await?;
        if self.sessions.remove(session) {
            self.save()?;
        }
        self.reconcile(renderer).await?;
        self.refresh_catalog().await?;
        self.refresh_local_sessions().await
    }

    async fn follow(
        &mut self,
        update: ServerUpdate,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match update {
            ServerUpdate::Desktop(DesktopEvent::Disconnected { message, .. }) => {
                self.connected = false;
                self.message = message;
            }
            ServerUpdate::Desktop(event) => {
                if !self.connected {
                    self.client.reconnect().await?;
                    self.connected = true;
                    self.message.clear();
                    self.refresh_local_sessions().await?;
                }
                if let DesktopEvent::RemoteHosts(hosts) = event {
                    self.catalog.remote_hosts = hosts;
                    self.refresh_catalog().await?;
                }
            }
            ServerUpdate::Activity(snapshot) => {
                // Attention keeps its last known state while activity is unavailable.
                if let TerminalActivitySnapshot::Known(activities) = snapshot {
                    renderer.notify(ShellCommand::Activity(activities)).await;
                }
            }
            ServerUpdate::Agents(snapshot) => {
                renderer.notify(ShellCommand::Agents(snapshot)).await;
            }
            // The quake has no Agents panel to show usage or apps' items in.
            ServerUpdate::Usage(_) | ServerUpdate::AppItems(_) | ServerUpdate::AppNames(_) => {}
        }
        Ok(())
    }

    /// Matches the window's session tabs to the quake's sessions, in order.
    async fn reconcile(&self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let inventory = renderer.tabs().await?;
        let expected: Vec<String> = self.sessions.as_slice().iter().map(tab_key).collect();
        let close: Vec<u64> = inventory
            .iter()
            .filter(|tab| is_session_key(&tab.key) && !expected.contains(&tab.key))
            .map(|tab| tab.id)
            .collect();
        let create: Vec<NativeSessionTab> = self
            .sessions
            .as_slice()
            .iter()
            .filter(|session| {
                let key = tab_key(session);
                !inventory.iter().any(|tab| tab.key == key)
            })
            .map(|session| NativeSessionTab {
                key: tab_key(session),
                session: session.clone(),
                title: session.name().to_string(),
                project: self.project(session),
            })
            .collect();
        let ordered = inventory
            .iter()
            .filter(|tab| is_session_key(&tab.key))
            .map(|tab| tab.key.as_str())
            .eq(expected.iter().map(String::as_str));
        if close.is_empty() && create.is_empty() && ordered {
            return Ok(());
        }
        renderer
            .update_tabs(&NativeTabUpdate {
                close,
                create,
                order: expected,
            })
            .await
    }

    fn project(&self, session: &HostSession) -> Option<NativeTabProject> {
        self.catalog
            .sessions
            .iter()
            .find(|entry| &entry.session == session)
            .map(|entry| NativeTabProject {
                id: entry.project.clone(),
                name: entry.project_name.clone(),
                appearance: entry.appearance.clone(),
            })
    }

    async fn refresh_catalog(&mut self) -> anyhow::Result<()> {
        self.catalog = self.client.catalog(self.profile_id).await?;
        Ok(())
    }

    async fn refresh_local_sessions(&mut self) -> anyhow::Result<()> {
        self.local_sessions = self.client.local_sessions().await?;
        Ok(())
    }

    fn save(&self) -> anyhow::Result<()> {
        self.settings.save(&QuakeSettings {
            profile: Some(self.profile_id),
            sessions: self.sessions.as_slice().to_vec(),
        })
    }

    fn report(&mut self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            tracing::warn!(error = format!("{error:#}"), "the quake request failed");
            self.message = format!("{error:#}");
        }
    }

    /// Names the quake's sessions on every host, so the server reports their attention.
    fn activity_subscriptions(
        &self,
        viewed: Option<&HostSession>,
    ) -> TerminalActivitySubscriptions {
        TerminalActivitySubscriptions::from_sessions(self.sessions.as_slice(), viewed)
    }

    /// Sessions named after the quake's base that run on this machine or, by their latest
    /// listing, on a configured host.
    fn running_scratch_sessions(&self) -> Vec<HostSession> {
        let local = self
            .local_sessions
            .iter()
            .filter(|name| self.base.names(name))
            .map(|name| HostSession::local(name.clone()));
        let remote = self.catalog.remote_hosts.iter().flat_map(|state| {
            let names = match &state.listing {
                RemoteHostListing::Running(names) => names.as_slice(),
                RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. } => &[],
            };
            names
                .iter()
                .filter(|name| self.base.names(name))
                .map(|name| HostSession::remote(state.host.clone(), name.clone()))
        });
        local.chain(remote).collect()
    }

    fn status(&self) -> DesktopStatus {
        DesktopStatus {
            profiles: self
                .catalog
                .profiles
                .iter()
                .map(|profile| ProfileChoice {
                    id: profile.id(),
                    name: profile.name().to_string(),
                })
                .collect(),
            profile_id: Some(self.profile_id),
            connected: self.connected,
            message: self.message.clone(),
            offline_hosts: self
                .catalog
                .remote_hosts
                .iter()
                .filter(|state| matches!(state.listing, RemoteHostListing::Unreachable { .. }))
                .map(|state| state.host.clone())
                .collect(),
        }
    }
}

/// What the quake waits on: the window's events, `None` once it dropped their sender, and the
/// server's updates.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
}

/// A saved session runs when its machine lists it: this machine's current sessions, or a
/// configured host whose latest listing does not show it ended.
fn still_runs(
    session: &HostSession,
    local_sessions: &[SessionName],
    remote_hosts: &[RemoteHostSessions],
) -> bool {
    match session.host() {
        None => local_sessions.contains(session.name()),
        Some(host) => remote_hosts
            .iter()
            .find(|state| &state.host == host)
            .is_some_and(|state| !state.listing.lists_as_ended(session.name())),
    }
}

fn configured_hosts(catalog: &TerminalCatalog) -> Vec<RemoteHost> {
    catalog
        .remote_hosts
        .iter()
        .map(|state| state.host.clone())
        .collect()
}

fn tab_key(session: &HostSession) -> String {
    format!("{TAB_KEY_PREFIX}{}", session.key())
}

fn is_session_key(key: &str) -> bool {
    key.starts_with(TAB_KEY_PREFIX)
}

fn session_for_key(key: &str) -> Option<HostSession> {
    HostSession::from_key(key.strip_prefix(TAB_KEY_PREFIX)?)
}

async fn focus(session: &HostSession, renderer: &ShellRenderer) -> anyhow::Result<()> {
    let key = tab_key(session);
    if let Some(tab) = renderer.tabs().await?.iter().find(|tab| tab.key == key) {
        renderer.focus_tab(tab.id).await?;
    }
    Ok(())
}

/// Closes every picker, which the quake's own list replaces when no session shows.
async fn close_pickers(renderer: &ShellRenderer) -> anyhow::Result<()> {
    for tab in renderer.tabs().await? {
        if !is_session_key(&tab.key) {
            renderer.close_tab(tab.id).await?;
        }
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    #[test]
    fn only_a_current_listing_proves_a_saved_session_ended() {
        let listing = |listing| RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: host("notebook"),
            listing,
        };
        let remote = HostSession::remote(host("notebook"), session("quake"));
        for (hosts, runs) in [
            (
                vec![listing(RemoteHostListing::Running(vec![session("quake")]))],
                true,
            ),
            (vec![listing(RemoteHostListing::Running(Vec::new()))], false),
            (vec![listing(RemoteHostListing::Pending)], true),
            (
                vec![listing(RemoteHostListing::Unreachable {
                    reason: "refused".to_owned(),
                    last_known_sessions: Vec::new(),
                })],
                true,
            ),
            (Vec::new(), false),
        ] {
            assert_eq!(still_runs(&remote, &[], &hosts), runs, "{hosts:?}");
        }
        let local = HostSession::local(session("quake"));
        assert!(still_runs(&local, &[session("quake")], &[]));
        assert!(!still_runs(&local, &[session("quake-1")], &[]));
    }

    #[test]
    fn tab_keys_name_the_session_apart_from_picker_keys() {
        let settings = HostSession::local(session("settings"));
        assert_eq!(tab_key(&settings), "quake:settings");
        assert_eq!(session_for_key(&tab_key(&settings)), Some(settings));
        assert!(!is_session_key("settings"));
        assert!(!is_session_key(""));
        assert_eq!(session_for_key("settings"), None);
    }
}
