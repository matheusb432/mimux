//! What the tab row shows for each tab: its label, host, project, and mark, which the shell
//! derives from its tabs, the latest catalog, and the tabs' bells and agents.

use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{
    HostSession, ProjectId, RemoteHost, agents::SessionMark, terminal::SessionCompanion,
};

use super::{
    WindowShell,
    tabs::{LOCAL_SHELL_TITLE, NativeTabId, SETTINGS_TITLE, SessionTab},
};

/// A session tab's text: the session's own name and, when the tab title mode includes it, the
/// title of the program it shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabLabel {
    pub primary: String,
    pub program: Option<String>,
}

impl TabLabel {
    /// Splits a title that [`TerminalTabTitleMode::label`] composed, so the tab can set the
    /// program title apart from the session name. A remote tab's title leads with its host, and
    /// names only its session while the host is offline; its badge shows both instead.
    ///
    /// [`TerminalTabTitleMode::label`]: mimux_models::TerminalTabTitleMode::label
    #[must_use]
    pub fn new(session: &HostSession, title: &str) -> Self {
        let name = session.name().as_ref();
        let label = session
            .host()
            .and_then(|host| title.strip_prefix(host.as_ref())?.strip_prefix(": "))
            .unwrap_or(title);
        let offline = session.host().is_some()
            && label
                .strip_suffix(" (offline)")
                .is_some_and(|label| label == name);
        if offline || label == name {
            return Self {
                primary: name.to_owned(),
                program: None,
            };
        }
        match label
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(" | "))
        {
            Some(program) => Self {
                primary: name.to_owned(),
                program: Some(program.to_owned()),
            },
            None => Self {
                primary: label.to_owned(),
                program: None,
            },
        }
    }

    /// Names the project in place of the session when the project's tab title asks for it; an
    /// icon-only tab keeps the session's name for its tooltip and the window title.
    #[must_use]
    pub fn for_project(self, session: &HostSession, project: Option<&NativeTabProject>) -> Self {
        let Some(project) = project else {
            return self;
        };
        let session_name = session.name().as_ref();
        match project
            .appearance
            .terminal_tab_title()
            .name(project.name.as_ref(), session_name)
        {
            Some(name) if self.primary == session_name => Self {
                primary: name.to_owned(),
                ..self
            },
            Some(_) | None => self,
        }
    }
}

/// The host a tab on another machine names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostBadge {
    pub host: RemoteHost,
    /// The host's latest listing failed.
    pub offline: bool,
}

/// Where a tab sits in its run of same-project neighbors, which share one underline.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProjectRun {
    pub starts: bool,
    pub ends: bool,
}

/// What a tab shows, which outlasts its native tab: reopening a stopped session or the Settings
/// tab replaces its native tab with a new one, which the row keeps in the same place. A local
/// shell is its tab's own.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum TabRowKey {
    Session(HostSession),
    LocalShell(NativeTabId),
    Settings,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabRowEntry {
    pub id: NativeTabId,
    pub key: TabRowKey,
    pub label: TabLabel,
    pub host: Option<HostBadge>,
    pub project: Option<NativeTabProject>,
    /// What the tab's sessions, or its own bell, ask of the owner.
    pub mark: Option<SessionMark>,
    pub selected: bool,
    /// The terminal detached or its session ended; the tab offers to reopen it.
    pub stopped: bool,
    /// The tab shows its session's scratch companion rather than the session.
    pub scratch: bool,
}

/// Marks where each run of neighboring tabs from one project starts and ends; a tab without a
/// project forms its own run.
#[must_use]
pub fn project_runs(projects: &[Option<&ProjectId>]) -> Vec<ProjectRun> {
    let same = |left: Option<&ProjectId>, right: Option<&ProjectId>| {
        left.zip(right).is_some_and(|(left, right)| left == right)
    };
    projects
        .iter()
        .enumerate()
        .map(|(index, project)| ProjectRun {
            starts: index == 0 || !same(projects[index - 1], *project),
            ends: projects
                .get(index + 1)
                .is_none_or(|next| !same(*project, *next)),
        })
        .collect()
}

impl WindowShell {
    /// The tab row's entries in tab order: the session tabs, without those [tucked
    /// away](super::host_shelf) while their host is away, then the local shell tabs and the
    /// Settings tab, which name no host or project.
    #[must_use]
    pub fn tab_row(&self) -> Vec<TabRowEntry> {
        let selected = self.tabs.shown_in_row();
        let tucked = self.tucked_tabs();
        let own = |id: NativeTabId, key: TabRowKey, title: &str| TabRowEntry {
            id,
            key,
            label: TabLabel {
                primary: title.to_owned(),
                program: None,
            },
            host: None,
            project: None,
            mark: self.bells.contains(&id).then_some(SessionMark::Attention),
            selected: selected == Some(id),
            stopped: self.stop(id).is_some(),
            scratch: false,
        };
        let local_shells = self
            .tabs
            .local_shells()
            .iter()
            .map(|id| own(*id, TabRowKey::LocalShell(*id), LOCAL_SHELL_TITLE));
        let settings = self
            .tabs
            .settings()
            .map(|id| own(id, TabRowKey::Settings, SETTINGS_TITLE));
        self.tabs
            .sessions()
            .iter()
            .filter(|tab| !tucked.contains(&tab.id()))
            .map(|tab| {
                let project = self.current_project(tab);
                TabRowEntry {
                    id: tab.id(),
                    key: TabRowKey::Session(tab.session().clone()),
                    label: TabLabel::new(tab.session(), tab.title())
                        .for_project(tab.session(), project.as_ref()),
                    host: tab.session().host().map(|host| HostBadge {
                        host: host.clone(),
                        offline: self.status.offline_hosts.contains(host),
                    }),
                    project,
                    mark: self.mark(tab.id(), tab.session()),
                    selected: selected == Some(tab.id()),
                    stopped: self.stop(tab.id()).is_some(),
                    scratch: self.shown_companion(tab.id()) == Some(SessionCompanion::Scratch),
                }
            })
            .chain(local_shells)
            .chain(settings)
            .collect()
    }

    /// The tab's project as the latest catalog describes it, so appearance changes reach tabs
    /// already open.
    pub(super) fn current_project(&self, tab: &SessionTab) -> Option<NativeTabProject> {
        let project = tab.project()?;
        let current = self.catalog.as_ref().and_then(|catalog| {
            catalog
                .sessions
                .iter()
                .find(|entry| entry.project == project.id)
        });
        Some(current.map_or_else(
            || project.clone(),
            |entry| NativeTabProject {
                id: entry.project.clone(),
                name: entry.project_name.clone(),
                appearance: entry.appearance.clone(),
            },
        ))
    }

    fn mark(&self, id: NativeTabId, session: &HostSession) -> Option<SessionMark> {
        let attention_pending =
            self.bells.contains(&id) || self.activity.has_pending(std::slice::from_ref(session));
        SessionMark::new(self.agents.session_agents(session), attention_pending)
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectAppearance, ProjectName, project::terminal_tab_title::ProjectTerminalTabTitle,
    };

    use super::*;
    use crate::test_fixtures::{local, project_id, remote};

    #[test]
    fn labels_set_program_titles_apart_from_session_names() {
        let label = |session: &HostSession, title: &str| {
            let label = TabLabel::new(session, title);
            (label.primary, label.program)
        };
        let alpha = local("alpha");
        assert_eq!(label(&alpha, "alpha"), ("alpha".to_owned(), None));
        assert_eq!(
            label(&alpha, "alpha | claude"),
            ("alpha".to_owned(), Some("claude".to_owned()))
        );
        assert_eq!(label(&alpha, "claude"), ("claude".to_owned(), None));
        assert_eq!(label(&alpha, "alphabet"), ("alphabet".to_owned(), None));
    }

    #[test]
    fn remote_labels_drop_their_host_and_keep_program_titles_per_mode() {
        let remote = remote("notebook", "alpha-2");
        let label = |title: &str| {
            let label = TabLabel::new(&remote, title);
            (label.primary, label.program)
        };
        let named = ("alpha-2".to_owned(), None);
        assert_eq!(label("notebook: alpha-2"), named);
        assert_eq!(
            label("notebook: alpha-2 | vim notes.md"),
            ("alpha-2".to_owned(), Some("vim notes.md".to_owned()))
        );
        assert_eq!(
            label("notebook: vim notes.md"),
            ("vim notes.md".to_owned(), None)
        );
        assert_eq!(label("notebook: alpha-2 (offline)"), named);
        // A window keeping its own sessions titles them by name alone.
        assert_eq!(label("alpha-2"), named);
        assert_eq!(
            label("notebook: a title (offline)"),
            ("a title (offline)".to_owned(), None)
        );
    }

    #[test]
    fn labels_name_what_the_project_tab_title_asks_for() {
        let alpha = local("alpha-2");
        let project = |tab_title| NativeTabProject {
            id: project_id("ALP"),
            name: ProjectName::try_new("Alpha".to_owned()).unwrap(),
            appearance: ProjectAppearance::default().with_terminal_tab_title(tab_title),
        };
        let label = |title: &str, tab_title| {
            let label = TabLabel::new(&alpha, title).for_project(&alpha, Some(&project(tab_title)));
            (label.primary, label.program)
        };
        let claude = Some("claude".to_owned());
        assert_eq!(
            label("alpha-2 | claude", ProjectTerminalTabTitle::IconSessionName),
            ("alpha-2".to_owned(), claude.clone())
        );
        assert_eq!(
            label("alpha-2 | claude", ProjectTerminalTabTitle::ProjectName),
            ("Alpha".to_owned(), claude.clone())
        );
        assert_eq!(
            label("alpha-2 | claude", ProjectTerminalTabTitle::Icon),
            ("alpha-2".to_owned(), claude)
        );
        // The program's own title, shown alone, stays whatever the project's name.
        assert_eq!(
            label("claude", ProjectTerminalTabTitle::IconProjectName),
            ("claude".to_owned(), None)
        );
    }

    #[test]
    fn neighboring_tabs_of_one_project_share_a_run() {
        let (alpha, beta) = (project_id("ALP"), project_id("BET"));
        let runs = project_runs(&[
            Some(&alpha),
            Some(&alpha),
            Some(&beta),
            None,
            None,
            Some(&alpha),
        ]);
        let marks: Vec<_> = runs.iter().map(|run| (run.starts, run.ends)).collect();
        assert_eq!(
            marks,
            [
                (true, false),
                (false, true),
                (true, true),
                (true, true),
                (true, true),
                (true, true)
            ]
        );
    }
}
