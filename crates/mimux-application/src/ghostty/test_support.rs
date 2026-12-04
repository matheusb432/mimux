use std::{
    future::ready,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use mimux_models::{
    HostSession, Profile, ProfileFileFilter, ProfileId, ProfileName, ProfileTerminalTab, Project,
    ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
    RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName, TerminalMultiplexer,
    TerminalShellLifecycle,
    ghostty::{Appearance, InheritedAppearance},
    profiles::appearance::ProfileAppearance,
    terminal_catalog::TerminalCatalog,
};
use mimux_wire::ghostty::SavedSettings;

use super::{
    Desktop, apply_desktop_event,
    initialize_desktop::{self, InitializeDesktop},
    ports::{DesktopClient, DesktopRenderer, DesktopSettings, NativeTab, NativeTabUpdate},
};

pub(super) struct Client {
    pub profiles: Mutex<Vec<Profile>>,
    pub projects: Vec<Project>,
    pub live: Mutex<Vec<SessionName>>,
    pub saved_tabs: Mutex<Vec<HostSession>>,
    pub remote_created: Mutex<Vec<HostSession>>,
    pub remote_hosts: Mutex<Vec<RemoteHostSessions>>,
    pub active: Option<ProfileId>,
    pub lifecycle: TerminalShellLifecycle,
    pub reject_close: bool,
}

impl Client {
    pub fn new() -> Self {
        Self {
            profiles: Mutex::new(vec![
                profile(1, "Work", &["ALP"]),
                profile(2, "Phone", &["BET"]),
            ]),
            projects: vec![project("ALP", "alpha"), project("BET", "beta")],
            live: Mutex::new(vec![session("alpha")]),
            saved_tabs: Mutex::new(vec![HostSession::local(session("alpha"))]),
            remote_created: Mutex::new(Vec::new()),
            remote_hosts: Mutex::new(Vec::new()),
            active: Some(id(1)),
            lifecycle: TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux),
            reject_close: false,
        }
    }
}

impl DesktopClient for Client {
    fn refresh_remote_hosts(&self) -> impl Future<Output = anyhow::Result<()>> + Send {
        ready(Ok(()))
    }

    fn wake_remote_host(
        &self,
        _host: &RemoteHost,
    ) -> impl Future<Output = Result<(), super::ports::DesktopWakeError>> + Send {
        ready(Ok(()))
    }

    fn reconnect(&mut self) -> impl Future<Output = anyhow::Result<()>> + Send {
        ready(Ok(()))
    }
    fn profiles(&self) -> impl Future<Output = anyhow::Result<Vec<Profile>>> + Send {
        ready(Ok(self.profiles.lock().unwrap().clone()))
    }
    fn projects(&self) -> impl Future<Output = anyhow::Result<Vec<Project>>> + Send {
        ready(Ok(self.projects.clone()))
    }
    fn local_sessions(&self) -> impl Future<Output = anyhow::Result<Vec<SessionName>>> + Send {
        ready(Ok(self.live.lock().unwrap().clone()))
    }
    fn catalog(
        &self,
        profile_id: ProfileId,
    ) -> impl Future<Output = anyhow::Result<TerminalCatalog>> + Send {
        let projects = self.projects.iter().collect::<Vec<_>>();
        let saved_tabs = self
            .saved_tabs
            .lock()
            .unwrap()
            .iter()
            .filter_map(|session| {
                let (project, _) = mimux_models::find_project_session_owner(
                    &projects,
                    session.name(),
                    |project| project.mux_session_name(),
                )?;
                Some(ProfileTerminalTab::new(
                    project.id().clone(),
                    session.clone(),
                ))
            })
            .collect::<Vec<_>>();
        ready(Ok(TerminalCatalog::from_sources(
            profile_id,
            self.profiles.lock().unwrap().clone(),
            &self.projects,
            &self.live.lock().unwrap(),
            self.remote_hosts.lock().unwrap().clone(),
            &saved_tabs,
        )))
    }
    fn active_profile(&self) -> impl Future<Output = anyhow::Result<Option<ProfileId>>> + Send {
        ready(Ok(self.active))
    }
    fn terminal_lifecycle(
        &self,
    ) -> impl Future<Output = anyhow::Result<TerminalShellLifecycle>> + Send {
        ready(Ok(self.lifecycle))
    }
    fn ensure_session(
        &self,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        if let Some(host) = session.host() {
            self.remote_created.lock().unwrap().push(session.clone());
            let mut states = self.remote_hosts.lock().unwrap();
            if let Some(state) = states.iter_mut().find(|state| &state.host == host)
                && let RemoteHostListing::Running(sessions) = &mut state.listing
                && !sessions.contains(session.name())
            {
                sessions.push(session.name().clone());
            }
        } else {
            let mut sessions = self.live.lock().unwrap();
            if !sessions.contains(session.name()) {
                sessions.push(session.name().clone());
            }
        }
        ready(Ok(()))
    }
    fn delete_session(
        &self,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        if session.host().is_none() {
            self.live
                .lock()
                .unwrap()
                .retain(|live| live != session.name());
        } else {
            let mut hosts = self.remote_hosts.lock().unwrap();
            if let Some(state) = hosts
                .iter_mut()
                .find(|state| Some(&state.host) == session.host())
                && let RemoteHostListing::Running(sessions)
                | RemoteHostListing::Unreachable {
                    last_known_sessions: sessions,
                    ..
                } = &mut state.listing
            {
                sessions.retain(|name| name != session.name());
            }
        }
        self.saved_tabs.lock().unwrap().retain(|tab| tab != session);
        ready(Ok(()))
    }
    fn open_tab(
        &self,
        _: ProfileId,
        session: &HostSession,
        insert_after: Option<&HostSession>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        let mut tabs = self.saved_tabs.lock().unwrap();
        if !tabs.contains(session) {
            let index = insert_after
                .and_then(|anchor| tabs.iter().position(|tab| tab == anchor))
                .map_or(tabs.len(), |anchor_index| anchor_index + 1);
            tabs.insert(index, session.clone());
        }
        ready(Ok(()))
    }
    fn close_tab(
        &self,
        _: ProfileId,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        ready(if self.reject_close {
            Err(anyhow::anyhow!("remote close failed"))
        } else {
            self.saved_tabs.lock().unwrap().retain(|tab| tab != session);
            Ok(())
        })
    }
    fn add_profile_project(
        &self,
        profile_id: ProfileId,
        project: &ProjectId,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        let mut profiles = self.profiles.lock().unwrap();
        let added = profiles
            .iter_mut()
            .find(|profile| profile.id() == profile_id)
            .map(|profile| {
                let projects = profile
                    .projects()
                    .iter()
                    .map(|member| member.id().clone())
                    .chain(std::iter::once(project.clone()))
                    .collect::<Vec<_>>();
                *profile = Profile::try_new(
                    profile_id,
                    profile.name().clone(),
                    projects,
                    profile.file_filter(),
                    profile.appearance(),
                )?;
                anyhow::Ok(())
            });
        ready(added.unwrap_or_else(|| Err(anyhow::anyhow!("profile not found"))))
    }
    fn reorder_project_tabs(
        &self,
        project: &ProjectId,
        sessions: &[HostSession],
        sessions_observed: &[HostSession],
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        let projects = self.projects.iter().collect::<Vec<_>>();
        let mut tabs = self.saved_tabs.lock().unwrap();
        let project_tabs: Vec<HostSession> = tabs
            .iter()
            .filter(|session| {
                mimux_models::find_project_session_owner(&projects, session.name(), |project| {
                    project.mux_session_name()
                })
                .is_some_and(|(owner, _)| owner.id() == project)
            })
            .cloned()
            .collect();
        if project_tabs != sessions_observed {
            return ready(Err(anyhow::anyhow!(
                "another client changed these tabs first"
            )));
        }
        let reordered = mimux_models::reorder_sessions_in_place(&tabs, sessions);
        ready(match reordered {
            Some(reordered) => {
                *tabs = reordered;
                Ok(())
            }
            None => Err(anyhow::anyhow!("not the project's tabs")),
        })
    }
    fn reorder_profile_projects(
        &self,
        profile_id: ProfileId,
        projects: &[ProjectId],
        projects_observed: &[ProjectId],
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        let mut profiles = self.profiles.lock().unwrap();
        let reordered = profiles
            .iter_mut()
            .find(|profile| profile.id() == profile_id)
            .map(|profile| {
                let current: Vec<ProjectId> = profile
                    .projects()
                    .iter()
                    .map(|member| member.id().clone())
                    .collect();
                anyhow::ensure!(
                    current == projects_observed,
                    "another client changed the profile's projects first"
                );
                *profile = Profile::try_new(
                    profile_id,
                    profile.name().clone(),
                    projects.iter().cloned(),
                    profile.file_filter(),
                    profile.appearance(),
                )?;
                anyhow::Ok(())
            });
        ready(reordered.unwrap_or_else(|| Err(anyhow::anyhow!("profile not found"))))
    }
}

pub(super) struct Renderer {
    pub tabs: Mutex<Vec<NativeTab>>,
    /// The tabs the desktop asked to show, in order.
    pub focused: Mutex<Vec<u64>>,
    pub reloads: AtomicU64,
    pub moves: AtomicU64,
    id_next: AtomicU64,
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            tabs: Mutex::new(vec![NativeTab {
                id: 1,
                key: String::new(),
                session: None,
                title: "Mimux".to_owned(),
            }]),
            focused: Mutex::new(Vec::new()),
            reloads: AtomicU64::new(0),
            moves: AtomicU64::new(0),
            id_next: AtomicU64::new(2),
        }
    }
    pub fn keys(&self) -> Vec<String> {
        self.tabs
            .lock()
            .unwrap()
            .iter()
            .map(|tab| tab.key.clone())
            .collect()
    }
    pub fn titles(&self) -> Vec<String> {
        self.tabs
            .lock()
            .unwrap()
            .iter()
            .map(|tab| tab.title.clone())
            .collect()
    }
}

impl DesktopRenderer for Renderer {
    fn tabs(&self) -> impl Future<Output = anyhow::Result<Vec<NativeTab>>> + Send {
        ready(Ok(self
            .tabs
            .lock()
            .unwrap()
            .iter()
            .map(|tab| NativeTab {
                id: tab.id,
                key: tab.key.clone(),
                session: tab.session.clone(),
                title: tab.title.clone(),
            })
            .collect()))
    }
    fn update_tabs(
        &self,
        update: &NativeTabUpdate,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        let mut tabs = self.tabs.lock().unwrap();
        tabs.retain(|tab| !update.close.contains(&tab.id));
        for tab in &update.create {
            if !tabs.iter().any(|existing| existing.key == tab.key) {
                tabs.push(NativeTab {
                    id: self.id_next.fetch_add(1, Ordering::Relaxed),
                    key: tab.key.clone(),
                    session: Some(tab.session.clone()),
                    title: tab.title.clone(),
                });
            }
        }
        let mut position = 0;
        for key in &update.order {
            let Some(index) = tabs.iter().position(|tab| &tab.key == key) else {
                continue;
            };
            if index != position {
                self.moves.fetch_add(1, Ordering::Relaxed);
                tabs[position..=index].rotate_right(1);
            }
            position += 1;
        }
        ready(Ok(()))
    }
    fn create_picker_tab(&self) -> impl Future<Output = anyhow::Result<()>> + Send {
        self.tabs.lock().unwrap().push(NativeTab {
            id: self.id_next.fetch_add(1, Ordering::Relaxed),
            key: "settings".to_owned(),
            session: None,
            title: "Mimux".to_owned(),
        });
        ready(Ok(()))
    }
    fn close_tab(&self, id: u64) -> impl Future<Output = anyhow::Result<()>> + Send {
        self.tabs.lock().unwrap().retain(|tab| tab.id != id);
        ready(Ok(()))
    }
    fn focus_tab(&self, id: u64) -> impl Future<Output = anyhow::Result<()>> + Send {
        self.focused.lock().unwrap().push(id);
        ready(Ok(()))
    }
    fn set_tab_title(
        &self,
        id: u64,
        title: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        if let Some(tab) = self
            .tabs
            .lock()
            .unwrap()
            .iter_mut()
            .find(|tab| tab.id == id)
        {
            title.clone_into(&mut tab.title);
        }
        ready(Ok(()))
    }
    fn reload(&self) -> impl Future<Output = anyhow::Result<()>> + Send {
        self.reloads.fetch_add(1, Ordering::Relaxed);
        ready(Ok(()))
    }
}

pub(super) struct Settings {
    pub saved: Mutex<SavedSettings>,
    pub config: Mutex<Appearance>,
    pub shader_size: Mutex<Option<u64>>,
    pub reject_save: AtomicBool,
}

impl Settings {
    pub fn new() -> Self {
        Self {
            saved: Mutex::new(SavedSettings::default()),
            config: Mutex::new(Appearance::default()),
            shader_size: Mutex::new(None),
            reject_save: AtomicBool::new(false),
        }
    }
}

impl DesktopSettings for Settings {
    fn load(&self) -> anyhow::Result<SavedSettings> {
        Ok(self.saved.lock().unwrap().clone())
    }
    fn save(&self, settings: &SavedSettings) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.reject_save.load(Ordering::Relaxed),
            "settings persistence failed"
        );
        *self.saved.lock().unwrap() = settings.clone();
        Ok(())
    }
    fn write_config(&self, appearance: &Appearance) -> anyhow::Result<()> {
        *self.config.lock().unwrap() = appearance.clone();
        Ok(())
    }
    fn shader_file_size(&self, _: &Path) -> anyhow::Result<Option<u64>> {
        Ok(*self.shader_size.lock().unwrap())
    }
}

pub(super) struct Fixture {
    pub desktop: Desktop,
    pub client: Client,
    pub renderer: Renderer,
    pub settings: Settings,
}

impl Fixture {
    pub async fn apply(&mut self, event: super::DesktopEvent) -> anyhow::Result<()> {
        if let super::DesktopEvent::RemoteHosts(hosts) = &event {
            *self.client.remote_hosts.lock().unwrap() = hosts.clone();
        }
        apply_desktop_event::execute(
            event,
            &mut self.desktop,
            &mut self.client,
            &self.renderer,
            &self.settings,
        )
        .await
    }

    pub async fn remote_listing(
        &mut self,
        host_name: &str,
        listing: Result<Vec<SessionName>, String>,
    ) -> anyhow::Result<()> {
        let mut hosts = self.client.remote_hosts.lock().unwrap().clone();
        let state = hosts
            .iter_mut()
            .find(|state| state.host.as_ref() == host_name)
            .unwrap();
        state.listing = match listing {
            Ok(sessions) => RemoteHostListing::Running(sessions),
            Err(reason) => RemoteHostListing::Unreachable {
                cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                reason,
                last_known_sessions: state.listing.sessions_last_known().to_vec(),
            },
        };
        self.apply(super::DesktopEvent::RemoteHosts(hosts)).await
    }
}

pub(super) async fn fixture() -> anyhow::Result<Fixture> {
    fixture_with(&[], Settings::new()).await
}

/// A desktop listing the sessions of `hosts`, starting from `settings`.
pub(super) async fn fixture_with(hosts: &[&str], settings: Settings) -> anyhow::Result<Fixture> {
    let client = Client::new();
    *client.remote_hosts.lock().unwrap() = hosts
        .iter()
        .map(|name| RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: host(name),
            listing: RemoteHostListing::Pending,
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        })
        .collect();
    let renderer = Renderer::new();
    let desktop = initialize_desktop::execute(
        InitializeDesktop {
            requested_profile: None,
            inherited: inherited(),
        },
        &client,
        &settings,
    )
    .await?;
    Ok(Fixture {
        desktop,
        client,
        renderer,
        settings,
    })
}

pub(super) fn inherited() -> InheritedAppearance {
    InheritedAppearance {
        font: None,
        font_size_points: 12,
        theme: None,
        padding_points: 2,
        opacity_percent: 100,
        shaders: Vec::new(),
        animate: mimux_models::ghostty::config::CustomShaderAnimation::Focused,
        shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
    }
}

pub(super) fn id(value: i64) -> ProfileId {
    ProfileId::try_new(value).unwrap()
}
pub(super) fn session(name: &str) -> SessionName {
    SessionName::try_new(name.to_owned()).unwrap()
}

pub(super) fn host(name: &str) -> RemoteHost {
    RemoteHost::try_new(name.to_owned()).unwrap()
}

pub(super) fn remote(host_name: &str, name: &str) -> HostSession {
    HostSession::remote(host(host_name), session(name))
}

pub(super) fn profile(value: i64, name: &str, projects: &[&str]) -> Profile {
    Profile::try_new(
        id(value),
        ProfileName::try_new(name.to_owned()).unwrap(),
        projects
            .iter()
            .map(|id| ProjectId::try_new((*id).to_owned()).unwrap()),
        ProfileFileFilter::ProfileProjects,
        ProfileAppearance::try_new("code", "#ef72a8").unwrap(),
    )
    .unwrap()
}

pub(super) fn project(id: &str, name: &str) -> Project {
    Project::new(
        ProjectId::try_new(id.to_owned()).unwrap(),
        ProjectName::try_new(name.to_owned()).unwrap(),
        ProjectMuxSessionName::try_new(name.to_owned()).unwrap(),
        ProjectPath::try_new(format!("/{name}").into()).unwrap(),
        Some(ProjectColor::default()),
        ProjectStatus::Active,
    )
}
