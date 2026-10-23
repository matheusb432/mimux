//! What the tab row shows for each session tab, derived from the tab inventory alone.

use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{HostSession, RemoteHost};

use super::tabs::NativeTabId;

/// A session tab's text: the session's own name and, when the tab title mode includes it, the
/// title of the program it shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabLabel {
    pub primary: String,
    pub program: Option<String>,
}

impl TabLabel {
    /// Splits a title that [`TerminalTabTitleMode::label`] composed, so the tab can set the
    /// program title apart from the session name. A remote tab's host appears in its badge.
    ///
    /// [`TerminalTabTitleMode::label`]: mimux_models::TerminalTabTitleMode::label
    #[must_use]
    pub fn new(session: &HostSession, title: &str) -> Self {
        let name = session.name().as_ref();
        if session.host().is_some() || title == name {
            return Self {
                primary: name.to_owned(),
                program: None,
            };
        }
        match title
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(" | "))
        {
            Some(program) => Self {
                primary: name.to_owned(),
                program: Some(program.to_owned()),
            },
            None => Self {
                primary: title.to_owned(),
                program: None,
            },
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabRowEntry {
    pub id: NativeTabId,
    pub label: TabLabel,
    pub host: Option<HostBadge>,
    pub project: Option<NativeTabProject>,
    pub run: ProjectRun,
    pub attention: bool,
    pub selected: bool,
    /// The terminal detached or its session ended; the tab offers to reopen it.
    pub stopped: bool,
}

/// Marks where each run of neighboring tabs from one project starts and ends; a tab without a
/// project forms its own run.
#[must_use]
pub fn project_runs(projects: &[Option<&NativeTabProject>]) -> Vec<ProjectRun> {
    let same = |left: Option<&NativeTabProject>, right: Option<&NativeTabProject>| {
        left.zip(right)
            .is_some_and(|(left, right)| left.id == right.id)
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

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectColor, ProjectId, SessionName};

    use super::*;

    fn local(name: &str) -> HostSession {
        HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
    }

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
        let remote = HostSession::remote(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            SessionName::try_new("alpha-2".to_owned()).unwrap(),
        );
        assert_eq!(
            label(&remote, "notebook: alpha-2 (offline)"),
            ("alpha-2".to_owned(), None)
        );
    }

    #[test]
    fn neighboring_tabs_of_one_project_share_a_run() {
        let project = |id: &str| NativeTabProject {
            id: ProjectId::try_new(id.to_owned()).unwrap(),
            color: ProjectColor::from_rgb(1, 2, 3),
        };
        let (alpha, beta) = (project("ALP"), project("BET"));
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
