//! The session palette, without a toolkit: it searches the selected profile's sessions, projects,
//! and hosts and names what Enter does on each row; it also switches profiles, edits a profile's
//! projects, picks files to upload for the tab behind it, opens the task picker and the window's
//! Settings tab, and toggles its Appearance panel.
//!
//! The window shell shows the palette while its picker is selected, builds a [`PaletteContext`]
//! from its catalog and tabs, and applies the [`PaletteEffect`] each command returns: switching or
//! closing a tab itself, or asking the desktop with a [`PaletteRequest`], whose [`PaletteReply`]
//! comes back as a shell command. One request runs at a time; searching and moving stay
//! available meanwhile.

mod actions;
mod host_rows;
mod profile_pages;
mod requests;
mod selection;
mod session_rows;
mod shell;
mod view;

use std::collections::{HashMap, HashSet};

use mimux_models::{
    HostSession, ProfileId, ProjectId, RemoteHost, terminal_catalog::TerminalCatalog,
};

use self::{
    host_rows::{away_tab_rows, host_rows, hosts_row},
    profile_pages::{ProjectsPage, new_profile_row, new_project_row, profile_rows},
    requests::{Pending, PendingKind},
    session_rows::{appearance_row, session_rows, settings_row, task_row, upload_row},
    view::RowAction,
};
pub use self::{
    requests::{
        PaletteOutcome, PaletteReply, PaletteRequest, PaletteRequestId, PaletteRequestKind,
        ProfileProjects, ProfileProjectsUpdate,
    },
    view::{
        FooterHint, Highlighted, HostChip, KillConfirmation, Notice, PaletteRow, PaletteSection,
        PaletteView, RowIcon, RowKey,
    },
};
use super::{catalog_editor::CatalogEditorTarget, tabs::NativeTabId};

/// Bounds what the search field holds.
pub const QUERY_CHARS_MAX: usize = 64;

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
    /// Opens the card that edits the selected row's profile or project.
    EditRow,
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
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PaletteOpening {
    pub page: PalettePage,
    pub scope: SessionsScope,
    /// The session whose row the Sessions page selects once its catalog lists it.
    pub session: Option<HostSession>,
}

impl Default for PaletteOpening {
    fn default() -> Self {
        Self {
            page: PalettePage::Sessions,
            scope: SessionsScope::Every,
            session: None,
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
    /// Opens the task picker in the palette's place.
    OpenTaskPicker,
    /// Opens the card that edits or creates a profile or project in the palette's place.
    EditCatalog(CatalogEditorTarget),
    /// Asks the desktop to wake a configured host.
    WakeHost(RemoteHost),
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
    /// Whether the window has the task picker, which the task row opens.
    pub task_picker: bool,
    /// What the window offers for waking each configured host it offers anything for.
    pub host_wake_offers: Vec<(RemoteHost, super::host_wake::HostWakeOffer)>,
}

pub(super) struct TabContext<'a> {
    pub id: NativeTabId,
    pub session: &'a HostSession,
    pub stopped: bool,
    pub program: Option<String>,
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
        self.select_opened(opening.session, context);
        effect
    }

    /// Shows the Hosts page filtered to `host`, with the first of its tucked tabs selected, as
    /// the host's chip at the tab row's end asks.
    pub(super) fn show_host(&mut self, host: &RemoteHost, context: &PaletteContext<'_>) {
        self.show_page(PalettePage::Hosts);
        self.filter = host.to_string();
        let rows = self.rows(context).rows;
        self.selected = rows
            .iter()
            .find(|row| row.tab.is_some())
            .or(rows.first())
            .map(|row| row.key.clone());
    }

    /// Shows the Sessions page as `opening` asks while the palette shows.
    pub(super) fn show_sessions(&mut self, opening: PaletteOpening, context: &PaletteContext<'_>) {
        self.sessions_scope = opening.scope;
        self.show_page(PalettePage::Sessions);
        if opening.session.is_some() {
            self.query.clear();
        }
        self.select_opened(opening.session, context);
    }

    fn select_opened(&mut self, session: Option<HostSession>, context: &PaletteContext<'_>) {
        match session {
            Some(session) => self.selected = Some(RowKey::Session(session)),
            None => self.select_next_session(context),
        }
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
            PaletteCommand::EditRow => return self.edit_row(&rows.rows),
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
                        &context.host_wake_offers,
                        &self.query,
                        false,
                        &self.diagnostics_expanded,
                    ) {
                        rows.closest = rows.closest.or(Some(rows.rows.len()));
                        rows.rows.push(row);
                    }
                    let mut commands = [
                        upload_row(&context.upload, &self.query),
                        task_row(context.task_picker, &self.query),
                        settings_row(context.settings, &self.query),
                        appearance_row(context.appearance, &self.query),
                        hosts_row(catalog, &self.query),
                        new_project_row(&self.query),
                    ];
                    if catalog.sessions.is_empty() {
                        commands.rotate_right(1);
                    }
                    for row in commands.into_iter().flatten() {
                        rows.closest = rows.closest.or(Some(rows.rows.len()));
                        rows.rows.push(row);
                    }
                    rows
                },
            ),
            Page::Hosts => PageRows {
                rows: context.catalog.map_or_default(|catalog| {
                    let mut rows = host_rows(
                        catalog,
                        context.remote_agents,
                        &context.host_wake_offers,
                        &self.filter,
                        true,
                        &self.diagnostics_expanded,
                    );
                    rows.extend(away_tab_rows(catalog, context, &self.filter));
                    rows
                }),
                closest: Some(0),
            },
            Page::Profiles => {
                let mut rows = profile_rows(context, &self.filter);
                if context.catalog.is_some() {
                    rows.extend(new_profile_row(&self.filter));
                }
                PageRows {
                    rows,
                    closest: Some(0),
                }
            }
            Page::Projects(page) => PageRows {
                rows: page.editor.as_ref().map_or_default(|editor| {
                    let mut rows = editor.rows(&self.filter);
                    // A new project joins the profile the window shows.
                    if context.profile_id == Some(page.profile_id) {
                        rows.extend(new_project_row(&self.filter));
                    }
                    rows
                }),
                closest: Some(0),
            },
        }
    }
}

#[cfg(test)]
mod tests;
