//! The palette over a fixture catalog, with its tests split by area.

#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use mimux_models::{
    Profile, ProfileFileFilter, ProfileName, Project, ProjectColor, ProjectMuxSessionName,
    ProjectName, ProjectPath, ProjectStatus, RemoteHostListing, RemoteHostSessions,
    profiles::appearance::ProfileAppearance,
};

use super::*;
use crate::{
    test_fixtures::{host, local, project_id, remote, session_name},
    window_shell::host_wake::HostWakeOffer,
};

mod commands;
mod hosts;
mod profiles;
mod sessions;

/// `Work` holds `alpha` and `beta`; `gamma` is active outside it. This machine runs `alpha` and
/// `beta-1`; `notebook` runs `alpha` and `rig` does not answer.
struct Fixture {
    catalog: TerminalCatalog,
    remote_agents: Vec<mimux_models::agents::RemoteHostAgents>,
    tabs: Vec<(NativeTabId, HostSession, bool)>,
    shown: Option<HostSession>,
    palette: Palette,
    hideable: bool,
    profile_id: ProfileId,
    profile_bound: bool,
    settings: SettingsOffer,
    appearance: AppearanceOffer,
    upload: UploadOffer,
    task_picker: bool,
    host_wake_offers: Vec<(RemoteHost, HostWakeOffer)>,
}

fn profile(id: i64, name: &str, projects: &[&str]) -> Profile {
    Profile::try_new(
        ProfileId::try_new(id).unwrap(),
        ProfileName::try_new(name.to_owned()).unwrap(),
        projects.iter().map(|id| project_id(id)),
        ProfileFileFilter::ProfileProjects,
        ProfileAppearance::try_new("code", "#ef72a8").unwrap(),
    )
    .unwrap()
}

fn project(id: &str, session: &str) -> Project {
    Project::new(
        project_id(id),
        ProjectName::try_new(format!("{session} project")).unwrap(),
        ProjectMuxSessionName::try_new(session.to_owned()).unwrap(),
        ProjectPath::try_new(format!("/work/{session}").into()).unwrap(),
        Some(ProjectColor::default()),
        ProjectStatus::Active,
    )
}

fn profiles() -> Vec<Profile> {
    vec![
        profile(1, "Work", &["ALP", "BET"]),
        profile(2, "Phone", &["GAM"]),
    ]
}

fn projects() -> Vec<Project> {
    vec![
        project("ALP", "alpha"),
        project("BET", "beta"),
        project("GAM", "gamma"),
    ]
}

impl Fixture {
    fn new() -> Self {
        let hosts = vec![
            RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host("notebook"),
                listing: RemoteHostListing::Running(vec![session_name("alpha")]),
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            },
            RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host("rig"),
                listing: RemoteHostListing::Unreachable {
                    cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                    reason: "connection refused".to_owned(),
                    last_known_sessions: Vec::new(),
                },
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            },
        ];
        let catalog = TerminalCatalog::from_sources(
            ProfileId::try_new(1).unwrap(),
            profiles(),
            &projects(),
            &[session_name("alpha"), session_name("beta-1")],
            hosts,
            &[],
        );
        Self {
            catalog,
            remote_agents: Vec::new(),
            tabs: Vec::new(),
            shown: None,
            palette: Palette::default(),
            hideable: true,
            profile_id: ProfileId::try_new(1).unwrap(),
            profile_bound: true,
            settings: SettingsOffer::Closed,
            appearance: AppearanceOffer::Closed,
            upload: UploadOffer::Unavailable,
            task_picker: false,
            host_wake_offers: Vec::new(),
        }
    }

    /// A server that holds no project yet.
    fn without_projects() -> Self {
        Self {
            catalog: TerminalCatalog::from_sources(
                ProfileId::try_new(1).unwrap(),
                vec![profile(1, "Default", &[])],
                &[],
                &[],
                Vec::new(),
                &[],
            ),
            ..Self::new()
        }
    }

    fn context(&self) -> PaletteContext<'_> {
        PaletteContext {
            remote_agents: &self.remote_agents,
            catalog: Some(&self.catalog),
            profile_id: Some(self.profile_id),
            profile_bound: self.profile_bound,
            tabs: self
                .tabs
                .iter()
                .map(|(id, session, stopped)| TabContext {
                    id: *id,
                    session,
                    stopped: *stopped,
                    program: None,
                })
                .collect(),
            shown: self.shown.as_ref(),
            hideable: self.hideable,
            settings: self.settings,
            appearance: self.appearance,
            upload: self.upload.clone(),
            task_picker: self.task_picker,
            host_wake_offers: self.host_wake_offers.clone(),
        }
    }

    /// Runs `act` on the palette with the fixture's context, as the window shell does.
    fn with_context<T>(&mut self, act: impl FnOnce(&mut Palette, &PaletteContext<'_>) -> T) -> T {
        let mut palette = std::mem::take(&mut self.palette);
        let result = act(&mut palette, &self.context());
        self.palette = palette;
        result
    }

    fn command(&mut self, command: PaletteCommand) -> Option<PaletteEffect> {
        self.with_context(|palette, context| palette.command(command, context))
    }

    fn open(&mut self, page: PalettePage, scope: SessionsScope) -> Option<PaletteEffect> {
        self.open_on(PaletteOpening {
            page,
            scope,
            ..PaletteOpening::default()
        })
    }

    fn open_on(&mut self, opening: PaletteOpening) -> Option<PaletteEffect> {
        self.with_context(|palette, context| palette.open(opening, context))
    }

    fn search(&mut self, query: &str) {
        assert_eq!(
            self.command(PaletteCommand::SetText(query.to_owned())),
            None
        );
    }

    fn view(&self) -> PaletteView {
        self.palette.view(&self.context())
    }

    /// Each row but the window's commands as `section: title (host) -> verb`.
    fn rows(&self) -> Vec<String> {
        self.labeled_rows()
            .into_iter()
            .filter(|row| !row.starts_with("Commands:"))
            .collect()
    }

    /// Each row as `section: title (host) -> verb`.
    fn labeled_rows(&self) -> Vec<String> {
        self.view()
            .rows
            .iter()
            .map(|row| {
                let host = match &row.host {
                    Some(HostChip::Remote { host, offline, .. }) => {
                        format!(
                            " ({}{})",
                            host.text,
                            if *offline { ", offline" } else { "" }
                        )
                    }
                    Some(HostChip::Local) | None => String::new(),
                };
                format!(
                    "{}: {}{host} -> {}",
                    row.section.title(),
                    row.title.text,
                    row.verb
                )
            })
            .collect()
    }

    fn selected(&self) -> Option<String> {
        self.view().selected_row().map(|row| row.title.text.clone())
    }

    /// Selects the row titled `title`.
    fn select(&mut self, title: &str) {
        let index = self
            .view()
            .rows
            .iter()
            .position(|row| row.title.text == title)
            .unwrap();
        assert_eq!(self.command(PaletteCommand::Select(index)), None);
    }

    fn request(&mut self, command: PaletteCommand) -> PaletteRequest {
        request(self.command(command))
    }
}

/// The request `effect` asks the desktop; the test fails without one.
fn request(effect: Option<PaletteEffect>) -> PaletteRequest {
    effect
        .and_then(|effect| match effect {
            PaletteEffect::Request(request) => Some(request),
            _ => None,
        })
        .unwrap()
}

fn tab(id: u64) -> NativeTabId {
    NativeTabId::for_tests(id)
}
