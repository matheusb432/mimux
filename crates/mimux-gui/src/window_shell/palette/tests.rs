#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use mimux_models::{
    Profile, ProfileFileFilter, ProfileName, ProjectMuxSessionName, ProjectName, ProjectPath,
    ProjectStatus, RemoteHostListing, RemoteHostSessions, profiles::appearance::ProfileAppearance,
};

use super::*;
use crate::test_fixtures::{host, local, project_id, remote, session_name};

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
            },
            RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host("rig"),
                listing: RemoteHostListing::Unreachable {
                    reason: "connection refused".to_owned(),
                    last_known_sessions: Vec::new(),
                },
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
        self.with_context(|palette, context| palette.open(PaletteOpening { page, scope }, context))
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

#[test]
fn rows_split_existing_sessions_from_new_ones_and_name_their_host_and_enter_action() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), false)];

    assert_eq!(
        fixture.rows(),
        [
            "Sessions: alpha -> Switch to tab",
            "Sessions: alpha (notebook) -> Attach",
            "Sessions: beta-1 -> Attach",
            "Start new: New alpha-1 -> Start session",
            "Start new: New alpha-1 (notebook) -> Start on notebook",
            "Start new: New beta -> Start session",
            "Start new: New beta-2 -> Start session",
            "Start new: New beta (notebook) -> Start on notebook",
            "Start new: New gamma -> Add & open",
            "Start new: New gamma-1 -> Add & open",
            "Start new: New gamma (notebook) -> Add & open",
        ]
    );
    let view = fixture.view();
    assert_eq!(view.rows.iter().filter(|row| row.dimmed).count(), 3);
    assert_eq!(view.rows[0].tab, Some(tab(7)));
    assert_eq!(view.rows[0].detail.text, "Open tab · alpha project");
}

/// `mux` and `pwf` make up the profile; this machine runs `mux`, `mux-1`, `mux-2`, and `pwf`, and
/// the window holds tabs for `mux`, `mux-1`, and `pwf`.
fn new_tab_fixture() -> Fixture {
    let mut fixture = Fixture::new();
    fixture.catalog = TerminalCatalog::from_sources(
        ProfileId::try_new(1).unwrap(),
        vec![profile(1, "Work", &["MUX", "PWF"])],
        &[project("MUX", "mux"), project("PWF", "pwf")],
        &["mux", "mux-1", "mux-2", "pwf"].map(session_name),
        Vec::new(),
        &[],
    );
    fixture.tabs = ["mux", "mux-1", "pwf"]
        .into_iter()
        .zip(1..)
        .map(|(name, id)| (tab(id), local(name), false))
        .collect();
    fixture
}

#[test]
fn new_tab_lists_only_sessions_without_a_tab_and_selects_the_shown_projects_next_one() {
    let mut fixture = new_tab_fixture();
    fixture.shown = Some(local("pwf"));
    assert_eq!(
        fixture.open(PalettePage::Sessions, SessionsScope::WithoutTab),
        None
    );

    assert_eq!(
        fixture.rows(),
        [
            "Sessions: mux-2 -> Attach",
            "Start new: New mux-3 -> Start session",
            "Start new: New pwf-1 -> Start session",
        ]
    );
    assert_eq!(fixture.selected().as_deref(), Some("New pwf-1"));
    assert_eq!(fixture.view().scope, "Sessions to open in a new tab");

    fixture.search("mux-2");
    assert_eq!(fixture.selected().as_deref(), Some("mux-2"));
    fixture.search("");
    assert_eq!(fixture.selected().as_deref(), Some("New pwf-1"));

    fixture.shown = Some(local("mux-1"));
    assert_eq!(
        fixture.open(PalettePage::Sessions, SessionsScope::WithoutTab),
        None
    );
    assert_eq!(fixture.selected().as_deref(), Some("mux-2"));
}

#[test]
fn every_session_lists_open_tabs_first() {
    let mut fixture = new_tab_fixture();
    fixture.shown = Some(local("pwf"));
    assert_eq!(
        fixture.open(PalettePage::Sessions, SessionsScope::Every),
        None
    );

    assert_eq!(
        fixture.rows(),
        [
            "Sessions: mux -> Switch to tab",
            "Sessions: mux-1 -> Switch to tab",
            "Sessions: mux-2 -> Attach",
            "Sessions: pwf -> Switch to tab",
            "Start new: New mux-3 -> Start session",
            "Start new: New pwf-1 -> Start session",
        ]
    );
    assert_eq!(fixture.selected().as_deref(), Some("mux"));
}

#[test]
fn the_settings_row_follows_the_sessions_and_opens_the_settings_tab() {
    let mut fixture = Fixture::new();
    let rows = fixture.labeled_rows();
    assert_eq!(
        rows[rows.len() - 3..],
        [
            "Commands: Settings -> Open settings",
            "Commands: Appearance -> Show appearance",
            "Commands: Hosts -> Inspect hosts",
        ]
    );
    assert_eq!(fixture.selected().as_deref(), Some("alpha"));

    fixture.search("sett");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Settings -> Open settings"]
    );
    let view = fixture.view();
    assert_eq!(view.rows[0].title.positions, [0, 1, 2, 3]);
    assert_eq!(
        view.rows[0].detail.text,
        "Appearance, sessions, and profiles"
    );
    assert_eq!(fixture.selected().as_deref(), Some("Settings"));
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::OpenSettings)
    );

    fixture.settings = SettingsOffer::Open;
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Settings -> Switch to tab"]
    );
    fixture.search("zzz");
    assert_eq!(fixture.labeled_rows(), Vec::<String>::new());
    fixture.search("");
    fixture.settings = SettingsOffer::Unavailable;
    assert!(
        fixture
            .labeled_rows()
            .iter()
            .all(|row| !row.starts_with("Commands: Settings"))
    );
}

#[test]
fn the_appearance_row_toggles_the_appearance_panel() {
    let mut fixture = Fixture::new();
    fixture.search("appear");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Appearance -> Show appearance"]
    );
    assert_eq!(fixture.view().rows[0].title.positions, [0, 1, 2, 3, 4, 5]);
    assert_eq!(fixture.selected().as_deref(), Some("Appearance"));
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::ToggleAppearance)
    );

    fixture.appearance = AppearanceOffer::Open;
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Appearance -> Hide appearance"]
    );
}

#[test]
fn the_upload_row_precedes_settings_and_picks_files_or_says_why_it_cannot() {
    let mut fixture = Fixture::new();
    fixture.upload = UploadOffer::Available("Pastes their paths into notes".to_owned());
    let rows = fixture.labeled_rows();
    assert_eq!(
        rows[rows.len() - 4..],
        [
            "Commands: Upload files… -> Choose files",
            "Commands: Settings -> Open settings",
            "Commands: Appearance -> Show appearance",
            "Commands: Hosts -> Inspect hosts",
        ]
    );

    fixture.search("upl");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Upload files… -> Choose files"]
    );
    let view = fixture.view();
    assert_eq!(view.rows[0].title.positions, [0, 1, 2]);
    assert_eq!(view.rows[0].detail.text, "Pastes their paths into notes");
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::PickUploads)
    );

    fixture.search("files…");
    assert_eq!(
        fixture.view().rows[0].title.positions,
        [7, 8, 9, 10, 11, 12]
    );

    let reason = "notes is stopped. Reopen it, then drop the files again.";
    fixture.upload = UploadOffer::Refused(reason.to_owned());
    fixture.search("upload");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Upload files… -> Unavailable"]
    );
    assert!(fixture.view().rows[0].dimmed);
    assert_eq!(fixture.command(PaletteCommand::Activate), None);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Failure(reason.to_owned()))
    );

    fixture.upload = UploadOffer::Unavailable;
    assert_eq!(fixture.labeled_rows(), Vec::<String>::new());
}

#[test]
fn a_window_with_its_own_sessions_opens_every_projects_sessions_alike() {
    let mut fixture = Fixture::new();
    fixture.profile_bound = false;
    fixture.search("gamma");

    let view = fixture.view();
    let row = view.selected_row().unwrap();
    assert_eq!(row.title.text, "New gamma");
    assert_eq!(row.verb, "Start session");
    assert_eq!(row.detail.text, "New session in gamma project");
    assert!(view.rows.iter().all(|row| !row.dimmed));
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Open(local("gamma")));
}

#[test]
fn a_stopped_tab_reattaches_while_dormant_host_offers_stay_hidden() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), true)];
    fixture
        .palette
        .chosen_offer_hosts
        .insert(project_id("ALP"), host("rig"));
    assert_eq!(fixture.rows()[0], "Sessions: alpha -> Reattach");
    assert!(fixture.view().rows.iter().all(
        |row| !matches!(&row.host, Some(HostChip::Remote { host, .. }) if host.text == "rig")
    ));
    fixture.select("alpha");
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Open(local("alpha")));
}

#[test]
fn searching_a_dormant_host_exposes_status_retry_and_explicit_diagnostics() {
    let mut fixture = Fixture::new();
    fixture.search("rig");
    let row = fixture.view().selected_row().unwrap().clone();
    assert_eq!(row.key, RowKey::Host(host("rig")));
    assert_eq!(row.verb, "Retry");
    assert_eq!(row.detail.text, "Offline · Last seen: never");
    assert!(!row.detail.text.contains("connection refused"));
    fixture.command(PaletteCommand::ToggleHostDiagnostics);
    assert!(
        fixture
            .view()
            .selected_row()
            .unwrap()
            .detail
            .text
            .ends_with("connection refused")
    );
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::Refresh)
    );
}

#[test]
fn dormant_host_inspection_requires_its_name_or_the_hosts_view() {
    let mut fixture = Fixture::new();
    fixture.search("ri");
    assert!(
        fixture
            .view()
            .rows
            .iter()
            .all(|row| row.section != PaletteSection::Hosts)
    );
    fixture.open(PalettePage::Hosts, SessionsScope::Every);
    fixture.search("ri");
    assert_eq!(fixture.view().rows.len(), 1);
    assert_eq!(fixture.view().rows[0].key, RowKey::Host(host("rig")));
}

#[test]
fn offline_sessions_stay_in_open_tabs_and_out_of_generic_results() {
    let mut fixture = Fixture::new();
    let mut entry = fixture.catalog.sessions[0].clone();
    entry.session = remote("rig", "alpha");
    entry.live = true;
    fixture.catalog.sessions.push(entry);
    fixture.search("alpha");
    assert!(
        fixture
            .view()
            .rows
            .iter()
            .all(|row| row.key != RowKey::Session(remote("rig", "alpha")))
    );
    fixture.tabs.push((tab(8), remote("rig", "alpha"), false));
    let row = fixture
        .view()
        .rows
        .into_iter()
        .find(|row| row.key == RowKey::Session(remote("rig", "alpha")))
        .unwrap();
    assert_eq!(row.verb, "Switch to tab");
    assert_eq!(row.tab, Some(tab(8)));
    assert!(matches!(
        row.host,
        Some(HostChip::Remote { offline: true, .. })
    ));
}

#[test]
fn host_diagnostics_separate_agent_watch_failures_from_session_availability() {
    let mut fixture = Fixture::new();
    fixture
        .remote_agents
        .push(mimux_models::agents::RemoteHostAgents {
            host: host("notebook"),
            connection: mimux_models::RemoteHostConnection::default(),
            observation: mimux_models::agents::RemoteHostAgentsObservation::Unreachable(
                "watch failed".to_owned(),
            ),
        });
    fixture.open(PalettePage::Hosts, SessionsScope::Every);
    fixture.command(PaletteCommand::ToggleHostDiagnostics);
    let row = &fixture.view().rows[0];
    assert!(row.detail.text.starts_with("Online"));
    assert!(row.detail.text.contains("Sessions: Host is responding."));
    assert!(row.detail.text.contains("Agents: watch failed"));
}

#[test]
fn hosts_command_opens_every_configured_hosts_status() {
    let mut fixture = Fixture::new();
    fixture.search("Hosts");
    assert_eq!(fixture.command(PaletteCommand::Activate), None);
    assert_eq!(fixture.view().page, PalettePage::Hosts);
    assert_eq!(fixture.view().rows.len(), 2);
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().page, PalettePage::Sessions);
}

#[test]
fn an_exact_name_is_selected_first_even_among_new_sessions() {
    let mut fixture = Fixture::new();
    fixture.search("beta");

    assert_eq!(fixture.rows()[0], "Sessions: beta-1 -> Attach");
    assert_eq!(fixture.selected().as_deref(), Some("New beta"));
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Open(local("beta")));
}

#[test]
fn search_matches_projects_and_hosts_and_marks_matched_characters() {
    let mut fixture = Fixture::new();
    fixture.search("noteb");
    let view = fixture.view();
    assert!(view.rows.iter().all(|row| matches!(
        &row.host,
        Some(HostChip::Remote { host, .. }) if host.positions == [0, 1, 2, 3, 4]
    )));

    fixture.search("gamma proj");
    let view = fixture.view();
    let row = view.selected_row().unwrap();
    assert_eq!(row.title.text, "New gamma");
    assert_eq!(
        row.detail.text,
        "New session in gamma project, outside this profile"
    );
    let marked: String = row
        .detail
        .positions
        .iter()
        .map(|position| row.detail.text.chars().nth(*position).unwrap())
        .collect();
    assert_eq!(marked, "gamma proj");
}

#[test]
fn enter_switches_an_open_tab_here_and_asks_the_desktop_for_everything_else() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), false)];

    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::SelectTab(tab(7)))
    );
    fixture.search("alpha");
    fixture.command(PaletteCommand::Down);
    assert_eq!(fixture.selected().as_deref(), Some("alpha"));
    let attach = fixture.request(PaletteCommand::Activate);
    assert_eq!(
        attach.kind,
        PaletteRequestKind::Open(remote("notebook", "alpha"))
    );
    assert!(fixture.view().pending);

    fixture.search("gamma-1");
    let blocked = fixture.command(PaletteCommand::Activate);
    assert_eq!(blocked, None);
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));

    fixture.palette.reply(PaletteReply {
        id: attach.id,
        outcome: PaletteOutcome::Done,
    });
    let available = fixture.request(PaletteCommand::Activate);
    assert_eq!(
        available.kind,
        PaletteRequestKind::OpenAvailable(local("gamma-1"))
    );
}

#[test]
fn killing_asks_inline_first_and_only_for_running_profile_sessions() {
    let mut fixture = Fixture::new();
    fixture.search("beta-1");
    assert_eq!(fixture.command(PaletteCommand::Kill), None);
    let kill = fixture.view().kill.unwrap();
    assert_eq!(kill.row, 0);
    assert_eq!(kill.title, "Kill beta-1 on this machine?");
    assert_eq!(fixture.view().footer[0].label, "kill session");

    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().kill, None);
    assert_eq!(fixture.view().text, "beta-1");

    fixture.command(PaletteCommand::Kill);
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Kill(local("beta-1")));
    fixture.palette.reply(PaletteReply {
        id: PaletteRequestId(request.id.0 + 1),
        outcome: PaletteOutcome::Failed("stale".to_owned()),
    });
    assert!(fixture.view().pending);
    fixture.palette.reply(PaletteReply {
        id: request.id,
        outcome: PaletteOutcome::Done,
    });
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Success("Killed beta-1.".to_owned()))
    );

    for (query, hint) in [
        ("beta-2", "beta-2 is not running."),
        (
            "gamma",
            "Add this project to the profile before managing its sessions.",
        ),
    ] {
        fixture.search(query);
        fixture.command(PaletteCommand::Kill);
        assert_eq!(fixture.view().kill, None);
        assert_eq!(fixture.view().notice, Some(Notice::Hint(hint.to_owned())));
    }
}

#[test]
fn closing_a_row_closes_only_its_tab() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), false)];
    assert_eq!(
        fixture.command(PaletteCommand::CloseTab),
        Some(PaletteEffect::CloseTab(tab(7)))
    );
    fixture.search("beta-1");
    assert_eq!(fixture.command(PaletteCommand::CloseTab), None);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Hint("beta-1 has no open tab.".to_owned()))
    );
}

#[test]
fn offers_do_not_cycle_to_dormant_hosts() {
    let mut fixture = Fixture::new();
    fixture.select("New beta");
    fixture.command(PaletteCommand::Down);
    fixture.command(PaletteCommand::Down);
    let row = fixture.view().selected_row().unwrap().clone();
    assert_eq!(row.key, RowKey::Session(remote("notebook", "beta")));
    assert!(matches!(
        row.host,
        Some(HostChip::Remote { cycles: false, .. })
    ));
    fixture.command(PaletteCommand::CycleHost { forward: true });
    assert_eq!(fixture.view().selected_row().unwrap().key, row.key);
}

#[test]
fn filtering_the_best_offline_match_selects_the_next_closest_available_result() {
    let mut fixture = Fixture::new();
    let mut stale = fixture.catalog.sessions[0].clone();
    stale.session = remote("rig", "bet");
    stale.project = project_id("BET");
    stale.project_name = ProjectName::try_new("beta project".to_owned()).unwrap();
    fixture.catalog.sessions.push(stale);
    fixture.search("bet");
    assert_eq!(fixture.view().rows[0].key, RowKey::Session(local("beta-1")));
    assert_eq!(
        fixture.view().selected_row().unwrap().key,
        RowKey::Session(local("beta"))
    );
}

#[test]
fn a_disappearing_host_offer_selects_the_matching_local_session() {
    let mut fixture = Fixture::new();
    fixture.palette.selected = Some(RowKey::Session(remote("notebook", "beta")));
    fixture
        .catalog
        .sessions
        .retain(|entry| entry.session.host() != Some(&host("notebook")));
    let row = fixture.view().selected_row().unwrap().clone();
    assert_eq!(row.key, RowKey::Session(local("beta")));
    assert_eq!(row.verb, "Start session");
}

#[test]
fn escape_steps_back_and_hides_only_with_a_tab_to_return_to() {
    let mut fixture = Fixture::new();
    fixture.search("alp");
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().text, "");
    fixture.command(PaletteCommand::NextPage);
    assert_eq!(fixture.view().page, PalettePage::Profiles);
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().page, PalettePage::Sessions);
    assert_eq!(
        fixture.command(PaletteCommand::Dismiss),
        Some(PaletteEffect::Hide)
    );
    fixture.hideable = false;
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
}

#[test]
fn profiles_switch_and_open_their_project_editor() {
    let mut fixture = Fixture::new();
    fixture.command(PaletteCommand::NextPage);
    assert_eq!(
        fixture.rows(),
        ["Profiles: Work -> In use", "Profiles: Phone -> Use profile"]
    );
    fixture.command(PaletteCommand::Down);
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::SelectProfile(ProfileId::try_new(2).unwrap()))
    );
    assert_eq!(fixture.view().page, PalettePage::Sessions);

    fixture.command(PaletteCommand::NextPage);
    let load = fixture.request(PaletteCommand::EditProjects);
    assert_eq!(
        load.kind,
        PaletteRequestKind::LoadProfileProjects(ProfileId::try_new(1).unwrap())
    );
    assert_eq!(fixture.view().empty.as_deref(), Some("Loading projects…"));
}

#[test]
fn refreshing_says_the_hosts_were_asked() {
    let mut fixture = Fixture::new();
    assert_eq!(
        fixture.command(PaletteCommand::Refresh),
        Some(PaletteEffect::Refresh)
    );
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));
}

#[test]
fn the_profiles_page_opens_on_the_profile_in_use() {
    let mut fixture = Fixture::new();
    fixture.profile_id = ProfileId::try_new(2).unwrap();
    fixture.command(PaletteCommand::NextPage);
    assert_eq!(fixture.selected().as_deref(), Some("Phone"));
}

#[test]
fn the_project_editor_toggles_reorders_and_saves_against_the_members_it_read() {
    let mut fixture = Fixture::new();
    let load = request(fixture.open(
        PalettePage::Projects(ProfileId::try_new(1).unwrap()),
        SessionsScope::Every,
    ));
    let loaded = || ProfileProjects {
        profile: profile(1, "Work", &["ALP", "BET"]),
        projects: projects(),
    };
    fixture.palette.reply(PaletteReply {
        id: load.id,
        outcome: PaletteOutcome::ProfileProjects(loaded()),
    });
    assert_eq!(
        fixture.rows(),
        [
            "In this profile: alpha project -> Remove",
            "In this profile: beta project -> Remove",
            "Other active projects: gamma project -> Add",
        ]
    );
    fixture.search("gam");
    fixture.command(PaletteCommand::Activate);
    fixture.command(PaletteCommand::Dismiss);
    fixture.command(PaletteCommand::MoveProject { toward_start: true });
    fixture.command(PaletteCommand::MoveProject { toward_start: true });
    assert_eq!(fixture.selected().as_deref(), Some("gamma project"));
    assert_eq!(fixture.view().scope, "Projects in Work, unsaved");

    let save = fixture.request(PaletteCommand::SaveProjects);
    let update = ProfileProjectsUpdate {
        profile_id: ProfileId::try_new(1).unwrap(),
        project_ids: vec![project_id("GAM"), project_id("ALP"), project_id("BET")],
        observed: vec![project_id("ALP"), project_id("BET")],
    };
    assert_eq!(
        save.kind,
        PaletteRequestKind::SaveProfileProjects(update.clone())
    );

    let reload = request(fixture.palette.reply(PaletteReply {
        id: save.id,
        outcome: PaletteOutcome::Failed("profile projects changed".to_owned()),
    }));
    fixture.palette.reply(PaletteReply {
        id: reload.id,
        outcome: PaletteOutcome::ProfileProjects(ProfileProjects {
            profile: profile(1, "Work", &["BET"]),
            projects: projects(),
        }),
    });
    let retry = fixture.request(PaletteCommand::SaveProjects);
    assert_eq!(
        retry.kind,
        PaletteRequestKind::SaveProfileProjects(ProfileProjectsUpdate {
            observed: vec![project_id("BET")],
            ..update
        })
    );
    fixture.palette.reply(PaletteReply {
        id: retry.id,
        outcome: PaletteOutcome::Done,
    });
    assert_eq!(fixture.view().page, PalettePage::Profiles);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Success("Saved Work's projects.".to_owned()))
    );
}
