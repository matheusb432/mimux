//! What the palette shows: its rows with their icons, hosts, and Enter actions, the selection,
//! the kill confirmation, notices, and the keys its footer names.

use mimux_models::{
    HostSession, ProfileId, ProjectColor, ProjectIcon, ProjectId, RemoteHost,
    profiles::appearance::ProfileAppearance,
};

use super::{
    Page, Palette, PaletteContext, PalettePage, SessionsScope,
    profile_pages::{ProjectsEditor, profile_name},
    session_rows::kill_confirmation,
};
use crate::window_shell::{catalog_editor::CatalogEditorTarget, tabs::NativeTabId};

/// Text with the characters that matched the search marked.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Highlighted {
    pub text: String,
    /// Character indices of `text` to mark.
    pub positions: Vec<usize>,
}

impl Highlighted {
    pub(super) fn plain(text: String) -> Self {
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
    /// The window's tabs on hosts that are asleep or off, which the tab row tucks away.
    AwayTabs,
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
            Self::AwayTabs => "Tabs on hosts asleep or off",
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
    /// A profile's icon in its color.
    Profile(ProfileAppearance),
    Upload,
    Task,
    Settings,
    Appearance,
    Host,
    /// Creates a profile or project.
    Create,
}

/// Identifies a row across updates, so the selection follows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RowKey {
    Session(HostSession),
    Profile(ProfileId),
    Project(ProjectId),
    Upload,
    Task,
    Settings,
    Appearance,
    Hosts,
    Host(RemoteHost),
    NewProject,
    NewProfile,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RowAction {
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
    OpenTaskPicker,
    ShowHosts,
    RetryHost,
    WakeHost(RemoteHost),
    /// The tab behind the palette takes no files, for this reason.
    UploadRefused(String),
    /// Opens the card that creates a profile or project.
    Create(CatalogEditorTarget),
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
    pub(super) action: RowAction,
    /// A session row's project.
    pub(super) project: Option<ProjectId>,
    pub(super) killable: bool,
    /// The sessions a host offer can move between, in catalog order.
    pub(super) offer_hosts: Vec<HostSession>,
}

impl PaletteRow {
    /// The profile or project the row names, which its card edits.
    #[must_use]
    pub fn edit_target(&self) -> Option<CatalogEditorTarget> {
        match &self.key {
            RowKey::Profile(id) => Some(CatalogEditorTarget::Profile(*id)),
            RowKey::Project(id) if self.icon != RowIcon::MissingProject => {
                Some(CatalogEditorTarget::Project(id.clone()))
            }
            RowKey::Session(_) => self.project.clone().map(CatalogEditorTarget::Project),
            _ => None,
        }
    }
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

impl Palette {
    pub(in crate::window_shell) fn view(&self, context: &PaletteContext<'_>) -> PaletteView {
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
            notice: self
                .notice
                .clone()
                .or_else(|| self.first_project_hint(context, &rows).map(Notice::Hint)),
            footer: self.footer(
                rows.get(selected.unwrap_or(usize::MAX)),
                kill.is_some(),
                context.hideable,
            ),
            rows,
            selected,
            kill,
            pending: self.pending.is_some(),
        }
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

    /// What to do on a page that lists no project yet, beside its command rows.
    fn first_project_hint(
        &self,
        context: &PaletteContext<'_>,
        rows: &[PaletteRow],
    ) -> Option<String> {
        let projectless = match &self.page {
            Page::Sessions => context
                .catalog
                .is_some_and(|catalog| catalog.sessions.is_empty()),
            Page::Projects(_) => {
                !rows.is_empty()
                    && rows
                        .iter()
                        .all(|row| row.section == PaletteSection::Commands)
            }
            Page::Profiles | Page::Hosts => false,
        };
        (projectless && self.text().trim().is_empty())
            .then(|| "No projects yet. Add a folder to open terminals in it.".to_owned())
    }

    fn empty_text(&self, context: &PaletteContext<'_>) -> String {
        match &self.page {
            Page::Sessions if context.catalog.is_none() => "Waiting for the server…".to_owned(),
            Page::Sessions => format!("No session matches “{}”.", self.query.trim()),
            Page::Profiles => "No profile matches the filter.".to_owned(),
            Page::Hosts => "No configured host matches the filter.".to_owned(),
            Page::Projects(page) if page.editor.is_none() => "Loading projects…".to_owned(),
            Page::Projects(_) if self.filter.trim().is_empty() => "No projects yet.".to_owned(),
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
                let mut hints = selected.map_or_default(session_row_hints);
                hints.push(hint("Tab", "profiles"));
                if !self.query.is_empty() {
                    hints.push(hint("Esc", "clear"));
                } else if hideable {
                    hints.push(hint("Esc", "close"));
                }
                hints
            }
            Page::Hosts if selected.is_some_and(|row| row.tab.is_some()) => vec![
                hint("Enter", "show tab"),
                hint("Del", "close tab"),
                hint("Tab", "sessions"),
                hint("Esc", "back"),
            ],
            Page::Hosts => vec![
                hint(
                    "Enter",
                    &selected.map_or_else(|| "retry".to_owned(), |row| row.verb.to_lowercase()),
                ),
                hint("→", "diagnostics"),
                hint("Tab", "sessions"),
                hint("Esc", "back"),
            ],
            Page::Profiles => vec![
                hint("Enter", "use profile"),
                hint("F2", "edit profile"),
                hint("→", "its projects"),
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
                hint("F2", "edit project"),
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
        row.edit_target().map(|_| ("F2", "edit project".to_owned())),
    ]
    .into_iter()
    .flatten()
    .map(|(keys, label)| FooterHint { keys, label })
    .collect()
}
