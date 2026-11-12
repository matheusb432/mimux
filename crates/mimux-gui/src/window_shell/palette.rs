//! The session palette, without a toolkit: it searches the selected profile's sessions, projects,
//! and hosts and names what Enter does on each row; it also switches profiles, edits a profile's
//! projects, picks files to upload for the tab behind it, opens the window's Settings tab, and
//! toggles its Appearance panel.
//!
//! The window shell shows the palette while its picker is selected, builds a [`PaletteContext`]
//! from its catalog and tabs, and applies the [`PaletteEffect`] each command returns: switching or
//! closing a tab itself, or asking the desktop with a [`PaletteRequest`], whose [`PaletteReply`]
//! comes back as a shell command. One request runs at a time; searching and moving stay
//! available meanwhile.

mod host_rows;
mod profile_pages;
mod session_rows;

use std::collections::{HashMap, HashSet};

use mimux_models::{
    HostSession, PROFILE_PROJECTS_MAX, Profile, ProfileId, Project, ProjectColor, ProjectIcon,
    ProjectId, RemoteHost, profiles::ProfileProjectsDraftError, terminal_catalog::TerminalCatalog,
};

use self::{
    host_rows::{host_rows, hosts_row},
    profile_pages::{ProjectsEditor, ProjectsPage, profile_name, profile_rows},
    session_rows::{appearance_row, kill_confirmation, session_rows, settings_row, upload_row},
};
use super::{
    RequestedProfile, ShellEvent, WindowSessions, WindowShell,
    row::TabLabel,
    side_panel::SidePanel,
    tabs::{NativeTabId, SessionTab},
    uploads,
};

/// Bounds what the search field holds.
pub const QUERY_CHARS_MAX: usize = 64;

/// Identifies one palette request, so a late reply cannot finish a newer one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PaletteRequestId(u64);

/// What the palette asks of the desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaletteRequest {
    pub id: PaletteRequestId,
    pub kind: PaletteRequestKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PaletteRequestKind {
    /// Opens a profile session's tab, attaching or starting the session.
    Open(HostSession),
    /// Adds the session's project to the profile, then opens it.
    OpenAvailable(HostSession),
    /// Ends the session; the server closes its saved tabs everywhere.
    Kill(HostSession),
    LoadProfileProjects(ProfileId),
    SaveProfileProjects(ProfileProjectsUpdate),
}

/// A profile's new members, and the members the editor read, which the server requires to be
/// current.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProjectsUpdate {
    pub profile_id: ProfileId,
    pub project_ids: Vec<ProjectId>,
    pub observed: Vec<ProjectId>,
}

/// A profile and every project, for the membership editor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProjects {
    pub profile: Profile,
    pub projects: Vec<Project>,
}

#[derive(Debug)]
pub struct PaletteReply {
    pub id: PaletteRequestId,
    pub outcome: PaletteOutcome,
}

#[derive(Debug)]
pub enum PaletteOutcome {
    Done,
    /// The request failed; the message explains how.
    Failed(String),
    ProfileProjects(ProfileProjects),
}

/// What the user does in the palette; the toolkit maps keys and clicks to these.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PaletteCommand {
    /// Replaces the shown page's search or filter text.
    SetText(String),
    Up,
    Down,
    First,
    Last,
    /// Selects the row at this index of [`PaletteView::rows`].
    Select(usize),
    /// Runs the selected row's Enter action.
    Activate,
    /// Moves the selected host offer to the next or previous host offering its project.
    CycleHost {
        forward: bool,
    },
    /// Asks to confirm killing the selected session.
    Kill,
    ConfirmKill,
    CancelKill,
    /// Closes the selected session's tab and keeps the session running.
    CloseTab,
    /// Switches between Sessions and Profiles.
    NextPage,
    /// Opens the selected profile's project editor.
    EditProjects,
    /// Moves the selected member one place toward the start or the end.
    MoveProject {
        toward_start: bool,
    },
    SaveProjects,
    /// Steps back: closes a confirmation, clears text, leaves the editor, then hides the palette.
    Dismiss,
    /// Asks the server for fresh host listings and sessions.
    Refresh,
    /// Shows or hides the selected host’s connection diagnostics.
    ToggleHostDiagnostics,
}

/// A page the palette can open on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PalettePage {
    Sessions,
    Profiles,
    Hosts,
    Projects(ProfileId),
}

/// Which sessions the Sessions page lists.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum SessionsScope {
    /// Open tabs, running sessions, and sessions Enter would start.
    #[default]
    Every,
    /// Only sessions without a tab in the window, as the `new_tab` keybinding and the new-tab
    /// buttons show them: an empty search selects the shown tab's project's first such session.
    WithoutTab,
}

/// The page a requested palette opens on, and the sessions its Sessions page lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PaletteOpening {
    pub page: PalettePage,
    pub scope: SessionsScope,
}

impl Default for PaletteOpening {
    fn default() -> Self {
        Self {
            page: PalettePage::Sessions,
            scope: SessionsScope::Every,
        }
    }
}

/// What the shell does for a palette command.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum PaletteEffect {
    SelectTab(NativeTabId),
    CloseTab(NativeTabId),
    SelectProfile(ProfileId),
    Request(PaletteRequest),
    Refresh,
    /// Hides the palette, returning to the tab behind it.
    Hide,
    /// Opens the Settings tab, or selects it when it is open.
    OpenSettings,
    /// Shows the Appearance panel, or hides it while it shows.
    ToggleAppearance,
    /// Picks files to upload for the tab behind the palette.
    PickUploads,
}

/// Whether the window has a Settings tab to offer, and whether it is open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SettingsOffer {
    /// The window has no Settings tab, as the quake.
    Unavailable,
    Closed,
    Open,
}

/// Whether the window's Appearance panel shows, which the Appearance row toggles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AppearanceOffer {
    Closed,
    Open,
}

/// Whether the tab behind the palette takes files, which the Upload files row picks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum UploadOffer {
    /// No session tab shows behind the palette.
    Unavailable,
    /// Says where the files go.
    Available(String),
    /// Says why the tab takes no files.
    Refused(String),
}

/// The catalog and tabs the palette reads.
pub(super) struct PaletteContext<'a> {
    pub catalog: Option<&'a TerminalCatalog>,
    pub remote_agents: &'a [mimux_models::agents::RemoteHostAgents],
    pub profile_id: Option<ProfileId>,
    /// Whether opening a session saves a profile tab, so projects outside the profile must join
    /// it first; otherwise every project's sessions open alike.
    pub profile_bound: bool,
    pub tabs: Vec<TabContext<'a>>,
    /// The session of the tab the palette shows over.
    pub shown: Option<&'a HostSession>,
    /// Whether hiding the palette leaves a session or Settings tab to show.
    pub hideable: bool,
    pub settings: SettingsOffer,
    pub appearance: AppearanceOffer,
    pub upload: UploadOffer,
}

pub(super) struct TabContext<'a> {
    pub id: NativeTabId,
    pub session: &'a HostSession,
    pub stopped: bool,
    pub program: Option<String>,
}

/// Text with the characters that matched the search marked.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Highlighted {
    pub text: String,
    /// Character indices of `text` to mark.
    pub positions: Vec<usize>,
}

impl Highlighted {
    fn plain(text: String) -> Self {
        Self {
            text,
            positions: Vec::new(),
        }
    }
}

/// The host a session row names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostChip {
    Local,
    Remote {
        host: Highlighted,
        /// The host's latest listing failed.
        offline: bool,
        /// The row can move to another host offering its project.
        cycles: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaletteSection {
    Sessions,
    StartNew,
    /// The window's own commands, such as uploading files or opening Settings.
    Commands,
    Profiles,
    Members,
    Available,
    Hosts,
}

impl PaletteSection {
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Sessions => "Sessions",
            Self::StartNew => "Start new",
            Self::Commands => "Commands",
            Self::Profiles => "Profiles",
            Self::Members => "In this profile",
            Self::Available => "Other active projects",
            Self::Hosts => "Hosts",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RowIcon {
    /// A project's icon in the project's color.
    Project {
        icon: ProjectIcon,
        color: ProjectColor,
    },
    /// A profile member missing from the project list.
    MissingProject,
    Profile,
    Upload,
    Settings,
    Appearance,
    Host,
}

/// Identifies a row across updates, so the selection follows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RowKey {
    Session(HostSession),
    Profile(ProfileId),
    Project(ProjectId),
    Upload,
    Settings,
    Appearance,
    Hosts,
    Host(RemoteHost),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RowAction {
    SwitchTab(NativeTabId),
    Open(HostSession),
    OpenAvailable(HostSession),
    Unreachable {
        host: RemoteHost,
        reason: String,
    },
    UseProfile(ProfileId),
    /// Returns to the current profile's sessions.
    CurrentProfile,
    ToggleProject(ProjectId),
    OpenSettings,
    ToggleAppearance,
    PickUploads,
    ShowHosts,
    RetryHost,
    /// The tab behind the palette takes no files, for this reason.
    UploadRefused(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaletteRow {
    pub key: RowKey,
    pub section: PaletteSection,
    pub icon: RowIcon,
    pub title: Highlighted,
    /// The program the session's tab shows.
    pub program: Option<String>,
    pub detail: Highlighted,
    pub host: Option<HostChip>,
    /// What Enter does, such as `Attach`.
    pub verb: String,
    /// Outside the profile, or a project the profile does not hold.
    pub dimmed: bool,
    /// The row's open tab, which the row can close.
    pub tab: Option<NativeTabId>,
    action: RowAction,
    /// A session row's project.
    project: Option<ProjectId>,
    killable: bool,
    /// The sessions a host offer can move between, in catalog order.
    offer_hosts: Vec<HostSession>,
}

/// The inline confirmation that replaces the row of a session about to be killed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KillConfirmation {
    pub row: usize,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Notice {
    Failure(String),
    Success(String),
    Hint(String),
}

/// A key and what it does, for the palette's footer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FooterHint {
    pub keys: &'static str,
    pub label: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaletteView {
    pub page: PalettePage,
    pub text: String,
    pub placeholder: &'static str,
    /// What the search covers, beside the field.
    pub scope: String,
    pub rows: Vec<PaletteRow>,
    pub selected: Option<usize>,
    pub kill: Option<KillConfirmation>,
    pub notice: Option<Notice>,
    pub pending: bool,
    /// Shown instead of rows when there are none.
    pub empty: Option<String>,
    pub footer: Vec<FooterHint>,
}

impl PaletteView {
    #[must_use]
    pub fn selected_row(&self) -> Option<&PaletteRow> {
        self.rows.get(self.selected?)
    }
}

enum Page {
    Sessions,
    Profiles,
    Hosts,
    Projects(ProjectsPage),
}

/// A page's rows in display order, and the index of the closest match, which a new search
/// selects.
struct PageRows {
    rows: Vec<PaletteRow>,
    closest: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PendingKind {
    Open,
    Kill,
    LoadProjects,
    SaveProjects,
}

struct Pending {
    id: PaletteRequestId,
    kind: PendingKind,
    /// Names the request's subject in its notice.
    subject: String,
}

pub struct Palette {
    page: Page,
    sessions_scope: SessionsScope,
    query: String,
    filter: String,
    selected: Option<RowKey>,
    /// The host whose offer each project shows; it outlives the palette being shown.
    chosen_offer_hosts: HashMap<ProjectId, RemoteHost>,
    diagnostics_expanded: HashSet<RemoteHost>,
    kill_pending: Option<HostSession>,
    pending: Option<Pending>,
    notice: Option<Notice>,
    request_next: u64,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            page: Page::Sessions,
            sessions_scope: SessionsScope::Every,
            query: String::new(),
            filter: String::new(),
            selected: None,
            chosen_offer_hosts: HashMap::new(),
            diagnostics_expanded: HashSet::new(),
            kill_pending: None,
            pending: None,
            notice: None,
            request_next: 1,
        }
    }
}

impl Palette {
    /// Starts showing on the opening's page, loading a project editor's profile.
    pub(super) fn open(
        &mut self,
        opening: PaletteOpening,
        context: &PaletteContext<'_>,
    ) -> Option<PaletteEffect> {
        self.reset();
        self.sessions_scope = opening.scope;
        let effect = self.show_page(opening.page);
        self.select_next_session(context);
        effect
    }

    /// Shows the Sessions page listing `scope` while the palette shows.
    pub(super) fn show_sessions(&mut self, scope: SessionsScope, context: &PaletteContext<'_>) {
        self.sessions_scope = scope;
        self.show_page(PalettePage::Sessions);
        self.select_next_session(context);
    }

    /// Selects what the search selects on the Sessions page when it lists sessions without a
    /// tab, which an empty search makes the shown tab's project's next session.
    fn select_next_session(&mut self, context: &PaletteContext<'_>) {
        if !matches!(self.page, Page::Sessions) || self.sessions_scope != SessionsScope::WithoutTab
        {
            return;
        }
        let rows = self.rows(context);
        self.selected = rows
            .closest
            .and_then(|index| rows.rows.get(index))
            .map(|row| row.key.clone());
    }

    /// Forgets what the user typed, selected, and awaited, keeping chosen offer hosts.
    pub(super) fn reset(&mut self) {
        let chosen_offer_hosts = std::mem::take(&mut self.chosen_offer_hosts);
        let request_next = self.request_next;
        *self = Self {
            chosen_offer_hosts,
            request_next,
            ..Self::default()
        };
    }

    pub(super) fn command(
        &mut self,
        command: PaletteCommand,
        context: &PaletteContext<'_>,
    ) -> Option<PaletteEffect> {
        // A failure stays until the search changes; selecting a row keeps any notice.
        let keeps_notice = match command {
            PaletteCommand::Select(_) => true,
            PaletteCommand::SetText(_) => false,
            _ => matches!(self.notice, Some(Notice::Failure(_))),
        };
        if !keeps_notice {
            self.notice = None;
        }
        let rows = self.rows(context);
        match command {
            PaletteCommand::ToggleHostDiagnostics => {
                self.toggle_host_diagnostics(&rows.rows);
            }
            PaletteCommand::SetText(text) => self.set_text(text, context),
            PaletteCommand::Up => self.step(&rows.rows, -1),
            PaletteCommand::Down => self.step(&rows.rows, 1),
            PaletteCommand::First => self.select_index(&rows.rows, 0),
            PaletteCommand::Last => {
                self.select_index(&rows.rows, rows.rows.len().saturating_sub(1));
            }
            PaletteCommand::Select(index) => self.select_index(&rows.rows, index),
            PaletteCommand::Activate if self.kill_pending.is_some() => return self.confirm_kill(),
            PaletteCommand::Activate => return self.activate(&rows.rows),
            PaletteCommand::CycleHost { forward } => {
                if !self.toggle_host_diagnostics(&rows.rows) {
                    self.cycle_host(&rows.rows, forward);
                }
            }
            PaletteCommand::Kill => self.request_kill(&rows.rows),
            PaletteCommand::ConfirmKill => return self.confirm_kill(),
            PaletteCommand::CancelKill => self.kill_pending = None,
            PaletteCommand::CloseTab => return self.close_tab(&rows.rows),
            PaletteCommand::NextPage => self.next_page(),
            PaletteCommand::EditProjects => return self.edit_projects(&rows.rows),
            PaletteCommand::MoveProject { toward_start } => self.move_project(toward_start),
            PaletteCommand::SaveProjects => return self.save_projects(),
            PaletteCommand::Dismiss => return self.dismiss(context),
            PaletteCommand::Refresh => {
                self.notice = Some(Notice::Hint(
                    "Asked every host for its sessions; rows change as they answer.".to_owned(),
                ));
                return Some(PaletteEffect::Refresh);
            }
        }
        None
    }

    /// Finishes the pending request the reply answers; a reply to an abandoned request does
    /// nothing.
    pub(super) fn reply(&mut self, reply: PaletteReply) -> Option<PaletteEffect> {
        if self
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != reply.id)
        {
            return None;
        }
        let pending = self.pending.take()?;
        match (pending.kind, reply.outcome) {
            (PendingKind::Kill, PaletteOutcome::Done) => {
                self.notice = Some(Notice::Success(format!("Killed {}.", pending.subject)));
            }
            (PendingKind::Open, PaletteOutcome::Done) => {}
            (PendingKind::SaveProjects, PaletteOutcome::Done) => {
                self.notice = Some(Notice::Success(format!(
                    "Saved {}'s projects.",
                    pending.subject
                )));
                self.page = Page::Profiles;
                self.filter.clear();
            }
            (PendingKind::SaveProjects, PaletteOutcome::Failed(error)) => {
                self.notice = Some(Notice::Failure(format!(
                    "Saving {}'s projects failed: {error}",
                    pending.subject
                )));
                // The editor keeps its draft and saves it over the server's current members.
                if let Page::Projects(page) = &self.page {
                    let profile_id = page.profile_id;
                    return self.request(
                        PendingKind::LoadProjects,
                        pending.subject,
                        PaletteRequestKind::LoadProfileProjects(profile_id),
                    );
                }
            }
            (PendingKind::LoadProjects, PaletteOutcome::ProfileProjects(loaded)) => {
                if let Page::Projects(page) = &mut self.page
                    && page.profile_id == loaded.profile.id()
                {
                    match &mut page.editor {
                        Some(editor) => editor.reload(loaded),
                        None => page.editor = Some(ProjectsEditor::new(loaded)),
                    }
                }
            }
            (_, PaletteOutcome::Failed(error)) => self.notice = Some(Notice::Failure(error)),
            (_, outcome) => {
                tracing::warn!(?outcome, "the palette ignored an unexpected reply");
            }
        }
        None
    }

    pub(super) fn view(&self, context: &PaletteContext<'_>) -> PaletteView {
        let rows = self.rows(context).rows;
        let selected = self.selected_index(&rows);
        let kill = self.kill_pending.as_ref().and_then(|session| {
            let row = rows
                .iter()
                .position(|row| matches!(&row.key, RowKey::Session(held) if held == session))?;
            Some(kill_confirmation(
                row,
                session,
                rows[row].program.as_deref(),
            ))
        });
        PaletteView {
            page: self.page(),
            text: self.text().to_owned(),
            placeholder: match self.page {
                Page::Sessions => "Search sessions",
                Page::Profiles => "Filter profiles",
                Page::Hosts => "Filter hosts",
                Page::Projects(_) => "Filter projects by name, ID, or path",
            },
            scope: self.scope(context),
            empty: rows.is_empty().then(|| self.empty_text(context)),
            footer: self.footer(
                rows.get(selected.unwrap_or(usize::MAX)),
                kill.is_some(),
                context.hideable,
            ),
            rows,
            selected,
            kill,
            notice: self.notice.clone(),
            pending: self.pending.is_some(),
        }
    }

    /// Opens `page` while the palette shows.
    pub(super) fn show_page(&mut self, page: PalettePage) -> Option<PaletteEffect> {
        self.selected = None;
        self.kill_pending = None;
        self.filter.clear();
        match page {
            PalettePage::Sessions => {
                self.page = Page::Sessions;
                None
            }
            PalettePage::Hosts => {
                self.page = Page::Hosts;
                None
            }
            PalettePage::Profiles => {
                self.page = Page::Profiles;
                None
            }
            PalettePage::Projects(profile_id) => {
                if self.pending.is_some() {
                    self.notice = Some(Notice::Hint(
                        "Wait for the current request to finish.".to_owned(),
                    ));
                    return None;
                }
                self.page = Page::Projects(ProjectsPage {
                    profile_id,
                    editor: None,
                });
                self.request(
                    PendingKind::LoadProjects,
                    String::new(),
                    PaletteRequestKind::LoadProfileProjects(profile_id),
                )
            }
        }
    }

    fn page(&self) -> PalettePage {
        match &self.page {
            Page::Sessions => PalettePage::Sessions,
            Page::Profiles => PalettePage::Profiles,
            Page::Hosts => PalettePage::Hosts,
            Page::Projects(page) => PalettePage::Projects(page.profile_id),
        }
    }

    fn text(&self) -> &str {
        match self.page {
            Page::Sessions => &self.query,
            Page::Profiles | Page::Hosts | Page::Projects(_) => &self.filter,
        }
    }

    fn rows(&self, context: &PaletteContext<'_>) -> PageRows {
        match &self.page {
            Page::Sessions => context.catalog.map_or(
                PageRows {
                    rows: Vec::new(),
                    closest: None,
                },
                |catalog| {
                    let mut rows = session_rows(
                        catalog,
                        context,
                        &self.query,
                        &self.chosen_offer_hosts,
                        self.sessions_scope,
                    );
                    for row in host_rows(
                        catalog,
                        context.remote_agents,
                        &self.query,
                        false,
                        &self.diagnostics_expanded,
                    ) {
                        rows.closest = rows.closest.or(Some(rows.rows.len()));
                        rows.rows.push(row);
                    }
                    let commands = [
                        upload_row(&context.upload, &self.query, &rows.rows),
                        settings_row(context.settings, &self.query, &rows.rows),
                        appearance_row(context.appearance, &self.query, &rows.rows),
                        hosts_row(catalog, &self.query, &rows.rows),
                    ];
                    for row in commands.into_iter().flatten() {
                        rows.closest = rows.closest.or(Some(rows.rows.len()));
                        rows.rows.push(row);
                    }
                    rows
                },
            ),
            Page::Hosts => PageRows {
                rows: context
                    .catalog
                    .map(|catalog| {
                        host_rows(
                            catalog,
                            context.remote_agents,
                            &self.filter,
                            true,
                            &self.diagnostics_expanded,
                        )
                    })
                    .unwrap_or_default(),
                closest: Some(0),
            },
            Page::Profiles => PageRows {
                rows: profile_rows(context, &self.filter),
                closest: Some(0),
            },
            Page::Projects(page) => PageRows {
                rows: page
                    .editor
                    .as_ref()
                    .map(|editor| editor.rows(&self.filter))
                    .unwrap_or_default(),
                closest: Some(0),
            },
        }
    }

    /// The selected row's index: the remembered row, else the profile in use, else the first.
    fn selected_index(&self, rows: &[PaletteRow]) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        self.selected
            .as_ref()
            .and_then(|key| rows.iter().position(|row| &row.key == key))
            .or_else(|| {
                let RowKey::Session(selected) = self.selected.as_ref()? else {
                    return None;
                };
                selected.host()?;
                rows.iter().position(|row| {
                    matches!(&row.key, RowKey::Session(session) if session.host().is_none() && session.name() == selected.name())
                })
            })
            .or_else(|| {
                rows.iter()
                    .position(|row| row.action == RowAction::CurrentProfile)
            })
            .or(Some(0))
    }

    fn select_index(&mut self, rows: &[PaletteRow], index: usize) {
        if let Some(row) = rows.get(index.min(rows.len().saturating_sub(1))) {
            self.selected = Some(row.key.clone());
        }
    }

    fn step(&mut self, rows: &[PaletteRow], delta: isize) {
        let Some(current) = self.selected_index(rows) else {
            return;
        };
        let index = current.saturating_add_signed(delta);
        self.select_index(rows, index);
    }

    fn set_text(&mut self, mut text: String, context: &PaletteContext<'_>) {
        if let Some((cut, _)) = text.char_indices().nth(QUERY_CHARS_MAX) {
            text.truncate(cut);
        }
        if text == self.text() {
            return;
        }
        self.kill_pending = None;
        let cleared = text.is_empty();
        match self.page {
            Page::Sessions => self.query = text,
            // Clearing a filter keeps the selected profile or project.
            Page::Profiles | Page::Hosts | Page::Projects(_) if cleared => {
                self.filter.clear();
                return;
            }
            Page::Profiles | Page::Hosts | Page::Projects(_) => self.filter = text,
        }
        let rows = self.rows(context);
        self.selected = rows
            .closest
            .and_then(|index| rows.rows.get(index))
            .map(|row| row.key.clone());
    }

    fn activate(&mut self, rows: &[PaletteRow]) -> Option<PaletteEffect> {
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            self.notice = Some(Notice::Hint(match self.page {
                Page::Sessions if self.query.trim().is_empty() => {
                    "No project sessions are available.".to_owned()
                }
                Page::Sessions => format!("No session matches “{}”.", self.query.trim()),
                Page::Profiles | Page::Hosts | Page::Projects(_) => {
                    "Nothing matches the filter.".to_owned()
                }
            }));
            return None;
        };
        let subject = row.title.text.clone();
        match row.action.clone() {
            RowAction::SwitchTab(tab) => Some(PaletteEffect::SelectTab(tab)),
            RowAction::Open(session) => self.request(
                PendingKind::Open,
                subject,
                PaletteRequestKind::Open(session),
            ),
            RowAction::OpenAvailable(session) => self.request(
                PendingKind::Open,
                subject,
                PaletteRequestKind::OpenAvailable(session),
            ),
            RowAction::Unreachable { host, reason } => {
                self.notice = Some(Notice::Failure(format!("{host} is unreachable: {reason}")));
                None
            }
            RowAction::UseProfile(profile_id) => {
                self.show_page(PalettePage::Sessions);
                self.query.clear();
                Some(PaletteEffect::SelectProfile(profile_id))
            }
            RowAction::CurrentProfile => {
                self.show_page(PalettePage::Sessions);
                None
            }
            RowAction::ToggleProject(project_id) => {
                self.toggle_project(&project_id);
                None
            }
            RowAction::OpenSettings => Some(PaletteEffect::OpenSettings),
            RowAction::ToggleAppearance => Some(PaletteEffect::ToggleAppearance),
            RowAction::PickUploads => Some(PaletteEffect::PickUploads),
            RowAction::ShowHosts => self.show_page(PalettePage::Hosts),
            RowAction::RetryHost => {
                self.notice = Some(Notice::Hint("Retrying host connections…".to_owned()));
                Some(PaletteEffect::Refresh)
            }
            RowAction::UploadRefused(reason) => {
                self.notice = Some(Notice::Failure(reason));
                None
            }
        }
    }

    fn toggle_host_diagnostics(&mut self, rows: &[PaletteRow]) -> bool {
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            return false;
        };
        let RowKey::Host(host) = &row.key else {
            return false;
        };
        if !self.diagnostics_expanded.remove(host) {
            self.diagnostics_expanded.insert(host.clone());
        }
        true
    }

    fn cycle_host(&mut self, rows: &[PaletteRow], forward: bool) {
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            return;
        };
        let RowKey::Session(current) = &row.key else {
            return;
        };
        let hosts = &row.offer_hosts;
        let Some(position) = hosts.iter().position(|session| session == current) else {
            return;
        };
        if hosts.len() < 2 {
            return;
        }
        let next = if forward {
            (position + 1) % hosts.len()
        } else {
            (position + hosts.len() - 1) % hosts.len()
        };
        let Some(next) = hosts.get(next) else {
            return;
        };
        let (Some(host), Some(project)) = (next.host(), row.project.clone()) else {
            return;
        };
        self.chosen_offer_hosts.insert(project, host.clone());
        self.selected = Some(RowKey::Session(next.clone()));
    }

    fn request_kill(&mut self, rows: &[PaletteRow]) {
        if self.pending.is_some() {
            self.notice = Some(Notice::Hint(
                "Wait for the current request to finish.".to_owned(),
            ));
            return;
        }
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            return;
        };
        let RowKey::Session(session) = &row.key else {
            return;
        };
        if row.dimmed {
            self.notice = Some(Notice::Hint(
                "Add this project to the profile before managing its sessions.".to_owned(),
            ));
        } else if row.killable {
            self.kill_pending = Some(session.clone());
        } else {
            self.notice = Some(Notice::Hint(format!("{session} is not running.")));
        }
    }

    fn confirm_kill(&mut self) -> Option<PaletteEffect> {
        let session = self.kill_pending.take()?;
        self.request(
            PendingKind::Kill,
            session.to_string(),
            PaletteRequestKind::Kill(session),
        )
    }

    fn close_tab(&mut self, rows: &[PaletteRow]) -> Option<PaletteEffect> {
        let row = self
            .selected_index(rows)
            .and_then(|index| rows.get(index))?;
        let RowKey::Session(session) = &row.key else {
            return None;
        };
        let Some(tab) = row.tab else {
            self.notice = Some(Notice::Hint(format!("{session} has no open tab.")));
            return None;
        };
        self.notice = Some(Notice::Success(format!(
            "Closed {session}'s tab; the session keeps running."
        )));
        Some(PaletteEffect::CloseTab(tab))
    }

    fn next_page(&mut self) {
        let next = match self.page {
            Page::Sessions => PalettePage::Profiles,
            Page::Profiles | Page::Hosts | Page::Projects(_) => PalettePage::Sessions,
        };
        if matches!(&self.page, Page::Projects(page) if page.editor.as_ref().is_some_and(ProjectsEditor::dirty))
        {
            self.notice = Some(Notice::Hint(
                "Save the project changes with Ctrl+S, or press Esc to discard them.".to_owned(),
            ));
            return;
        }
        self.show_page(next);
    }

    fn edit_projects(&mut self, rows: &[PaletteRow]) -> Option<PaletteEffect> {
        let row = self
            .selected_index(rows)
            .and_then(|index| rows.get(index))?;
        let RowKey::Profile(profile_id) = row.key else {
            return None;
        };
        self.show_page(PalettePage::Projects(profile_id))
    }

    fn editor_mut(&mut self) -> Option<&mut ProjectsEditor> {
        match &mut self.page {
            Page::Projects(page) => page.editor.as_mut(),
            Page::Sessions | Page::Profiles | Page::Hosts => None,
        }
    }

    fn toggle_project(&mut self, project_id: &ProjectId) {
        let Some(editor) = self.editor_mut() else {
            return;
        };
        match editor.toggle(project_id) {
            Ok(()) => {}
            Err(ProfileProjectsDraftError::CapacityReached) => {
                self.notice = Some(Notice::Hint(format!(
                    "A profile holds at most {PROFILE_PROJECTS_MAX} projects."
                )));
            }
            Err(error) => self.notice = Some(Notice::Failure(error.to_string())),
        }
    }

    fn move_project(&mut self, toward_start: bool) {
        let Some(RowKey::Project(project_id)) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editor_mut() {
            editor.move_member(&project_id, toward_start);
        }
    }

    fn save_projects(&mut self) -> Option<PaletteEffect> {
        let editor = self.editor_mut()?;
        let Some(update) = editor.update() else {
            self.notice = Some(Notice::Hint("No project changes to save.".to_owned()));
            return None;
        };
        let subject = editor.profile().name().to_string();
        self.request(
            PendingKind::SaveProjects,
            subject,
            PaletteRequestKind::SaveProfileProjects(update),
        )
    }

    fn dismiss(&mut self, context: &PaletteContext<'_>) -> Option<PaletteEffect> {
        if self.kill_pending.take().is_some() {
            return None;
        }
        if !self.text().is_empty() {
            self.set_text(String::new(), context);
            return None;
        }
        match &self.page {
            Page::Projects(page) => {
                if let Some(editor) = page.editor.as_ref().filter(|editor| editor.dirty()) {
                    self.notice = Some(Notice::Hint(format!(
                        "Discarded {}'s project changes.",
                        editor.profile().name()
                    )));
                }
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.kind == PendingKind::LoadProjects)
                {
                    self.pending = None;
                }
                let profile = RowKey::Profile(page.profile_id);
                self.show_page(PalettePage::Profiles);
                self.selected = Some(profile);
                None
            }
            Page::Profiles | Page::Hosts => {
                self.show_page(PalettePage::Sessions);
                None
            }
            Page::Sessions if context.hideable => Some(PaletteEffect::Hide),
            Page::Sessions => None,
        }
    }

    fn request(
        &mut self,
        kind: PendingKind,
        subject: String,
        request: PaletteRequestKind,
    ) -> Option<PaletteEffect> {
        if self.pending.is_some() {
            self.notice = Some(Notice::Hint(
                "Wait for the current request to finish.".to_owned(),
            ));
            return None;
        }
        let id = PaletteRequestId(self.request_next);
        self.request_next = self.request_next.wrapping_add(1);
        self.pending = Some(Pending { id, kind, subject });
        Some(PaletteEffect::Request(PaletteRequest { id, kind: request }))
    }

    fn scope(&self, context: &PaletteContext<'_>) -> String {
        match &self.page {
            Page::Sessions => match self.sessions_scope {
                SessionsScope::Every => "Sessions, projects and hosts",
                SessionsScope::WithoutTab => "Sessions to open in a new tab",
            }
            .to_owned(),
            Page::Profiles => "Profiles".to_owned(),
            Page::Hosts => "Configured hosts".to_owned(),
            Page::Projects(page) => {
                let name = page
                    .editor
                    .as_ref()
                    .map(|editor| editor.profile().name().to_string())
                    .or_else(|| profile_name(context, page.profile_id))
                    .unwrap_or_else(|| "the profile".to_owned());
                let unsaved = if page.editor.as_ref().is_some_and(ProjectsEditor::dirty) {
                    ", unsaved"
                } else {
                    ""
                };
                format!("Projects in {name}{unsaved}")
            }
        }
    }

    fn empty_text(&self, context: &PaletteContext<'_>) -> String {
        match &self.page {
            Page::Sessions if context.catalog.is_none() => "Waiting for the server…".to_owned(),
            Page::Sessions if self.query.trim().is_empty() => {
                "This profile has no projects. Press Tab to choose a profile and add projects."
                    .to_owned()
            }
            Page::Sessions => format!("No session matches “{}”.", self.query.trim()),
            Page::Profiles => "No profile matches the filter.".to_owned(),
            Page::Hosts => "No configured host matches the filter.".to_owned(),
            Page::Projects(page) if page.editor.is_none() => "Loading projects…".to_owned(),
            Page::Projects(_) => "No project matches the filter.".to_owned(),
        }
    }

    /// The keys that apply to the selected row and page.
    fn footer(
        &self,
        selected: Option<&PaletteRow>,
        confirming: bool,
        hideable: bool,
    ) -> Vec<FooterHint> {
        let hint = |keys, label: &str| FooterHint {
            keys,
            label: label.to_owned(),
        };
        if confirming {
            return vec![hint("Enter", "kill session"), hint("Esc", "keep it")];
        }
        match &self.page {
            Page::Sessions => {
                let mut hints = selected.map(session_row_hints).unwrap_or_default();
                hints.push(hint("Tab", "profiles"));
                if !self.query.is_empty() {
                    hints.push(hint("Esc", "clear"));
                } else if hideable {
                    hints.push(hint("Esc", "close"));
                }
                hints
            }
            Page::Hosts => vec![
                hint("Enter", "retry"),
                hint("→", "diagnostics"),
                hint("Tab", "sessions"),
                hint("Esc", "back"),
            ],
            Page::Profiles => vec![
                hint("Enter", "use profile"),
                hint("→", "edit projects"),
                hint("Tab", "sessions"),
                hint("Esc", "back"),
            ],
            Page::Projects(_) => vec![
                hint(
                    "Enter",
                    if selected.is_some_and(|row| row.section == PaletteSection::Members) {
                        "remove"
                    } else {
                        "add"
                    },
                ),
                hint("Shift ↑ ↓", "reorder"),
                hint("Ctrl S", "save"),
                hint("Esc", "back"),
            ],
        }
    }
}

/// The keys that act on a session row.
fn session_row_hints(row: &PaletteRow) -> Vec<FooterHint> {
    [
        Some(("Enter", row.verb.to_lowercase())),
        matches!(row.key, RowKey::Host(_)).then(|| ("→", "diagnostics".to_owned())),
        (row.offer_hosts.len() > 1).then(|| ("← →", "host".to_owned())),
        row.killable
            .then(|| ("Ctrl Del", "kill session".to_owned())),
        row.tab.is_some().then(|| ("Del", "close tab".to_owned())),
    ]
    .into_iter()
    .flatten()
    .map(|(keys, label)| FooterHint { keys, label })
    .collect()
}

impl WindowShell {
    /// Asks the desktop for the picker, which shows the palette on its Sessions page.
    pub fn request_picker(&mut self) {
        self.request_sessions(SessionsScope::Every);
    }

    /// Shows the palette with every session, or hides it when a tab can take its place; returns
    /// whether either happened.
    pub fn toggle_picker(&mut self) -> bool {
        if self.palette_shown() {
            self.dismiss_picker();
            return !self.palette_shown();
        }
        self.request_picker();
        !self.closing
    }

    /// Asks the desktop for the picker, which shows the palette's Sessions page listing only
    /// sessions without a tab, with the shown tab's project's next one selected.
    pub fn request_new_tab_picker(&mut self) {
        self.request_sessions(SessionsScope::WithoutTab);
    }

    fn request_sessions(&mut self, scope: SessionsScope) {
        if self.closing {
            return;
        }
        if self.palette_shown {
            self.with_lifted(
                |shell| &mut shell.palette,
                |palette, shell| palette.show_sessions(scope, &shell.palette_context()),
            );
        } else {
            self.request_opening(PaletteOpening {
                page: PalettePage::Sessions,
                scope,
            });
        }
    }

    /// Shows the palette on `page`, asking the desktop for the picker when it is not shown.
    pub fn request_palette(&mut self, page: PalettePage) {
        if self.closing {
            return;
        }
        if self.palette_shown {
            let effect = self.palette.show_page(page);
            self.apply_palette_effect(effect);
        } else {
            self.request_opening(PaletteOpening {
                page,
                scope: SessionsScope::Every,
            });
        }
    }

    fn request_opening(&mut self, opening: PaletteOpening) {
        self.palette_requested = Some(opening);
        self.send(ShellEvent::NewTab);
    }

    #[must_use]
    pub const fn palette_shown(&self) -> bool {
        self.palette_shown && !self.closing
    }

    /// What the palette shows; `None` while it is hidden.
    #[must_use]
    pub fn palette_view(&self) -> Option<PaletteView> {
        self.palette_shown()
            .then(|| self.palette.view(&self.palette_context()))
    }

    pub fn palette_command(&mut self, command: PaletteCommand) {
        if !self.palette_shown() {
            return;
        }
        let effect = self.with_lifted(
            |shell| &mut shell.palette,
            |palette, shell| palette.command(command, &shell.palette_context()),
        );
        self.apply_palette_effect(effect);
    }

    pub(super) fn palette_context(&self) -> PaletteContext<'_> {
        let settings = match (&self.launcher.settings, self.tabs.settings()) {
            (None, _) => SettingsOffer::Unavailable,
            (Some(_), None) => SettingsOffer::Closed,
            (Some(_), Some(_)) => SettingsOffer::Open,
        };
        let appearance = if self.side_panel.is_shown(SidePanel::Appearance) {
            AppearanceOffer::Open
        } else {
            AppearanceOffer::Closed
        };
        PaletteContext {
            remote_agents: self.agents.remote_agents(),
            catalog: self.catalog.as_ref(),
            profile_id: self.status.profile_id,
            profile_bound: self.sessions == WindowSessions::ProfileTabs,
            tabs: self
                .tabs
                .sessions()
                .iter()
                .map(|tab| TabContext {
                    id: tab.id(),
                    session: tab.session(),
                    stopped: self.stop(tab.id()).is_some(),
                    program: TabLabel::new(tab.session(), tab.title()).program,
                })
                .collect(),
            shown: self
                .tabs
                .shown_in_row()
                .and_then(|id| self.tabs.session(id))
                .map(SessionTab::session),
            hideable: self.picker_closable() || self.tabs.settings().is_some(),
            settings,
            appearance,
            upload: uploads::upload_offer(
                &self.drop_plan(self.tabs.shown_in_row(), None),
                self.catalog.as_ref(),
            ),
        }
    }

    pub(super) fn apply_palette_effect(&mut self, effect: Option<PaletteEffect>) {
        match effect {
            None => {}
            Some(PaletteEffect::SelectTab(id)) => self.select(id),
            Some(PaletteEffect::CloseTab(id)) => self.close_by_user(id),
            Some(PaletteEffect::SelectProfile(profile)) => {
                self.select_profile(RequestedProfile::Id(profile));
            }
            Some(PaletteEffect::Request(request)) => {
                self.send(ShellEvent::Palette(request));
            }
            Some(PaletteEffect::Refresh) => {
                self.send(ShellEvent::NewTab);
            }
            Some(PaletteEffect::Hide) => self.dismiss_picker(),
            Some(PaletteEffect::OpenSettings) => {
                self.open_settings();
            }
            Some(PaletteEffect::ToggleAppearance) => {
                self.toggle_side_panel(SidePanel::Appearance);
                self.dismiss_picker();
            }
            Some(PaletteEffect::PickUploads) => self.pick_uploads(),
        }
    }
}

#[cfg(test)]
mod tests;
