//! Project sessions follow the grammar `<base>(-<index>)?`, where `<base>` is the project's
//! canonical session name and `<index>` is a positive integer without leading zeros.

use std::collections::HashSet;

use crate::{ProjectMuxSessionName, SessionName};

/// Orders a project's multiplexer sessions; the canonical session has index zero.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ProjectSessionIndex(u32);

impl ProjectSessionIndex {
    pub const CANONICAL: Self = Self(0);

    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn is_canonical(self) -> bool {
        self.0 == 0
    }

    pub(crate) fn parse_suffix(suffix: &str) -> Option<Self> {
        let leading_digit_is_nonzero = suffix
            .as_bytes()
            .first()
            .is_some_and(|byte| matches!(byte, b'1'..=b'9'));
        if !leading_digit_is_nonzero || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        suffix.parse().ok().map(Self)
    }
}

impl ProjectMuxSessionName {
    /// Parses `session` as this project's canonical session or one of its indexed sessions,
    /// without considering other projects' canonical names.
    #[must_use]
    pub fn session_index(&self, session: &SessionName) -> Option<ProjectSessionIndex> {
        let name = session.as_ref();
        if name == self.as_ref() {
            return Some(ProjectSessionIndex::CANONICAL);
        }
        name.strip_prefix(self.as_ref())?
            .strip_prefix('-')
            .and_then(ProjectSessionIndex::parse_suffix)
    }

    #[must_use]
    pub fn session_name(&self, index: ProjectSessionIndex) -> SessionName {
        if index.is_canonical() {
            SessionName::from(self.clone())
        } else {
            SessionName::from_project_suffix(self, index.get())
        }
    }

    /// Returns up to `count` of this project's session names, lowest index first, that `live`
    /// does not run and that this project owns among `projects`, rather than a project whose
    /// canonical name one is. `projects` holds this project.
    pub fn free_session_names<P>(
        &self,
        projects: &[P],
        canonical_name: impl Fn(&P) -> &Self,
        live: &[SessionName],
        count: usize,
    ) -> Vec<SessionName> {
        // Each running session and each other project's canonical name takes at most one name.
        let names_max = live.len() + projects.len() + count;
        (0..=u32::MAX)
            .map(|index| self.session_name(ProjectSessionIndex(index)))
            .take(names_max)
            .filter(|name| {
                !live.contains(name)
                    && find_project_session_owner(projects, name, &canonical_name)
                        .is_some_and(|(owner, _)| canonical_name(owner) == self)
            })
            .take(count)
            .collect()
    }

    /// Returns the lowest positive index whose session is absent from `taken`, which holds
    /// the existing sessions and every other project's canonical name.
    #[must_use]
    pub fn first_free_session_index<'a>(
        &self,
        taken: impl IntoIterator<Item = &'a SessionName>,
    ) -> Option<ProjectSessionIndex> {
        let used = taken
            .into_iter()
            .filter_map(|name| self.session_index(name))
            .map(ProjectSessionIndex::get)
            .collect::<HashSet<_>>();
        let candidates_max = u32::try_from(used.len()).ok()?.checked_add(1)?;
        (1..=candidates_max)
            .find(|index| !used.contains(index))
            .map(ProjectSessionIndex)
    }
}

/// Finds the project that owns `session` and the session's index there.
///
/// A canonical name wins over another project's indexed name, so `work-1` belongs to a project
/// named `work-1` before a project named `work`.
pub fn find_project_session_owner<'a, P>(
    projects: &'a [P],
    session: &SessionName,
    canonical_name: impl Fn(&P) -> &ProjectMuxSessionName,
) -> Option<(&'a P, ProjectSessionIndex)> {
    projects
        .iter()
        .find(|project| canonical_name(project).as_ref() == session.as_ref())
        .map(|project| (project, ProjectSessionIndex::CANONICAL))
        .or_else(|| {
            projects.iter().find_map(|project| {
                canonical_name(project)
                    .session_index(session)
                    .map(|index| (project, index))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(value: &str) -> ProjectMuxSessionName {
        ProjectMuxSessionName::try_new(value.to_owned()).unwrap()
    }

    fn session(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn session_index_accepts_the_canonical_name_and_positive_indexes_without_leading_zeros() {
        let project = canonical("work");
        for (name, index) in [
            ("work", Some(0)),
            ("work-1", Some(1)),
            ("work-2", Some(2)),
            ("work-12", Some(12)),
            ("work-4294967295", Some(u32::MAX)),
            ("work-4294967296", None),
            ("work-0", None),
            ("work-01", None),
            ("work-", None),
            ("work-1a", None),
            ("work-1-1", None),
            ("work1", None),
            ("workbench-1", None),
            ("other-1", None),
        ] {
            assert_eq!(
                project
                    .session_index(&session(name))
                    .map(ProjectSessionIndex::get),
                index,
                "session {name}"
            );
        }
    }

    #[test]
    fn session_name_round_trips_through_its_index() {
        let project = canonical("work");
        for index in [0, 1, 7, 42] {
            let index = ProjectSessionIndex::new(index);
            assert_eq!(
                project.session_index(&project.session_name(index)),
                Some(index)
            );
        }
        assert_eq!(
            project.session_name(ProjectSessionIndex::CANONICAL),
            session("work")
        );
        assert_eq!(
            project.session_name(ProjectSessionIndex::new(3)),
            session("work-3")
        );
    }

    #[test]
    fn first_free_session_index_fills_the_lowest_gap_and_skips_claimed_names() {
        let project = canonical("work");
        assert_eq!(
            project.first_free_session_index(&[session("work")]),
            Some(ProjectSessionIndex::new(1))
        );
        assert_eq!(
            project.first_free_session_index(&[
                session("work-1"),
                session("work-3"),
                session("other-2"),
            ]),
            Some(ProjectSessionIndex::new(2))
        );
        assert_eq!(
            project.first_free_session_index(&[
                session("work"),
                session("work-1"),
                session("work-2"),
            ]),
            Some(ProjectSessionIndex::new(3))
        );
    }

    #[test]
    fn canonical_names_win_collisions_with_another_projects_indexed_names() {
        let projects = [canonical("work"), canonical("work-1"), canonical("note")];
        let owner = |name: &str| {
            find_project_session_owner(&projects, &session(name), |project| project)
                .map(|(project, index)| (project.as_ref(), index.get()))
        };

        assert_eq!(owner("work"), Some(("work", 0)));
        assert_eq!(owner("work-1"), Some(("work-1", 0)));
        assert_eq!(owner("work-2"), Some(("work", 2)));
        assert_eq!(owner("work-1-3"), Some(("work-1", 3)));
        assert_eq!(owner("work-01"), None);
        assert_eq!(owner("unmanaged"), None);
    }

    #[test]
    fn free_session_names_skip_running_sessions_and_other_projects_canonical_names() {
        let projects = [canonical("work"), canonical("work-1"), canonical("note")];
        let free = |project: &str, live: &[&str], count: usize| {
            let live = live.iter().map(|name| session(name)).collect::<Vec<_>>();
            canonical(project)
                .free_session_names(&projects, |project| project, &live, count)
                .into_iter()
                .map(SessionName::into_inner)
                .collect::<Vec<_>>()
        };

        assert_eq!(free("work", &[], 3), ["work", "work-2", "work-3"]);
        assert_eq!(
            free("work", &["work", "work-2", "work-4"], 3),
            ["work-3", "work-5", "work-6"]
        );
        assert_eq!(free("work-1", &["work-1"], 2), ["work-1-1", "work-1-2"]);
        assert_eq!(free("work", &[], 0), Vec::<String>::new());
        assert_eq!(
            free("absent", &[], 2),
            Vec::<String>::new(),
            "a project outside `projects` owns no names there"
        );
    }
}
