//! Where a drop on the tab row leaves the window's session tabs, which the window shows at once
//! while the desktop saves the move, and why a move did not save.

use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_models::{HostSession, ProjectBeside, ProjectId, reorder_sessions_in_place};

use super::{ShellEvent, WindowShell, tabs::SessionTab};

/// Why the desktop could not save a move, which put the tabs back, for the tab row's end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMoveFailure {
    /// Tells this failure from an earlier one with the same message.
    pub id: u64,
    pub message: String,
}

/// The sessions of `tabs`, each with its project, in the order `drop` leaves them: a project's
/// tabs in their new places, or a project's run moved as a block beside its neighbor's run; none
/// when the drop names tabs or projects the row no longer shows.
#[must_use]
pub fn moved_order(
    tabs: &[(HostSession, Option<ProjectId>)],
    drop: &MoveDesktopTabs,
) -> Option<Vec<HostSession>> {
    let sessions: Vec<HostSession> = tabs.iter().map(|(session, _)| session.clone()).collect();
    match drop {
        MoveDesktopTabs::Tabs {
            sessions: reordered,
            ..
        } => reorder_sessions_in_place(&sessions, reordered),
        MoveDesktopTabs::Project { project, beside } => moved_project_order(tabs, project, beside),
    }
}

/// Ghostty's `move_tab` for tab `index` of `tabs` within its project's run, the neighboring tabs
/// of its project: the run's sessions with the tab moved `offset` places, wrapping around the
/// run's ends as Ghostty wraps around its tab list; none when the tab has no project or would stay
/// in place, as the only tab of its run does.
#[must_use]
pub fn shifted_tab_move(
    tabs: &[(HostSession, Option<ProjectId>)],
    index: usize,
    offset: isize,
) -> Option<MoveDesktopTabs> {
    let project = tabs.get(index)?.1.as_ref()?;
    let in_project = |tab: &&(HostSession, Option<ProjectId>)| tab.1.as_ref() == Some(project);
    let start = index - tabs[..index].iter().rev().take_while(in_project).count();
    let end = index + 1 + tabs[index + 1..].iter().take_while(in_project).count();
    let mut sessions: Vec<HostSession> = tabs[start..end]
        .iter()
        .map(|(session, _)| session.clone())
        .collect();
    let from = index - start;
    let shift = usize::try_from(offset.rem_euclid(isize::try_from(sessions.len()).ok()?)).ok()?;
    let to = (from + shift) % sessions.len();
    if to == from {
        return None;
    }
    let moved = sessions.remove(from);
    sessions.insert(to, moved);
    Some(MoveDesktopTabs::Tabs {
        project: project.clone(),
        sessions,
    })
}

/// A run of one project's neighboring tabs, or a tab without a project, by the tabs' indexes.
struct RowUnit<'a> {
    project: Option<&'a ProjectId>,
    tabs: Vec<usize>,
}

/// The sessions of `tabs` with every tab of `project` moved as one run beside the run of its
/// neighbor. Runs take the places of runs in their new order, and tabs without a project keep
/// theirs.
fn moved_project_order(
    tabs: &[(HostSession, Option<ProjectId>)],
    project: &ProjectId,
    beside: &ProjectBeside,
) -> Option<Vec<HostSession>> {
    let mut units: Vec<RowUnit<'_>> = Vec::new();
    for (index, (_, tab_project)) in tabs.iter().enumerate() {
        match units.last_mut() {
            Some(unit) if tab_project.is_some() && unit.project == tab_project.as_ref() => {
                unit.tabs.push(index);
            }
            Some(_) | None => units.push(RowUnit {
                project: tab_project.as_ref(),
                tabs: vec![index],
            }),
        }
    }
    let moved: Vec<usize> = units
        .iter()
        .filter(|unit| unit.project == Some(project))
        .flat_map(|unit| unit.tabs.iter().copied())
        .collect();
    if moved.is_empty() {
        return None;
    }
    let mut runs: Vec<&[usize]> = units
        .iter()
        .filter(|unit| {
            unit.project
                .is_some_and(|unit_project| unit_project != project)
        })
        .map(|unit| unit.tabs.as_slice())
        .collect();
    let neighbor = |run: &&[usize]| tabs[run[0]].1.as_ref() == Some(beside.neighbor());
    let index = match beside {
        ProjectBeside::After(_) => runs.iter().rposition(neighbor)? + 1,
        ProjectBeside::Before(_) => runs.iter().position(neighbor)?,
    };
    runs.insert(index, &moved);
    let mut runs = runs.into_iter();
    let order = units
        .iter()
        .filter_map(|unit| match unit.project {
            Some(_) => runs.next(),
            None => Some(unit.tabs.as_slice()),
        })
        .flatten()
        .map(|index| tabs[*index].0.clone())
        .collect();
    Some(order)
}

impl WindowShell {
    /// Shows the row's tabs in the order `drop` leaves them and asks the desktop to save it,
    /// forgetting why an earlier move failed. A window that keeps its own sessions moves none.
    pub fn move_tabs(&mut self, drop: MoveDesktopTabs) {
        if !self.moves_tabs() {
            return;
        }
        if let Some(order) = moved_order(&self.session_projects(), &drop) {
            self.tabs.arrange_sessions(&order);
        }
        self.tab_move_failure = None;
        self.send(ShellEvent::MoveTabs(drop));
    }

    /// Ghostty's `move_tab`: moves the shown tab `offset` places within its project's run of
    /// tabs, wrapping around the run's ends, as a drag within the run moves it, and asks the
    /// desktop to save the order. Returns whether the tab moved: a tab outside every project, the
    /// Settings tab, the only tab of its run, and the tabs of a window that keeps its own sessions
    /// stay where they are. The places are those of the tabs the row shows, so the tab steps
    /// over tabs [tucked away](super::host_shelf), which keep theirs.
    pub fn move_shown_tab(&mut self, offset: isize) -> bool {
        if !self.moves_tabs() {
            return false;
        }
        let Some(shown) = self.tabs.shown_in_row() else {
            return false;
        };
        let tucked = self.tucked_tabs();
        let row: Vec<_> = self
            .tabs
            .sessions()
            .iter()
            .filter(|tab| !tucked.contains(&tab.id()))
            .collect();
        let Some(index) = row.iter().position(|tab| tab.id() == shown) else {
            return false;
        };
        let row: Vec<_> = row
            .into_iter()
            .map(|tab| self.session_project(tab))
            .collect();
        let Some(drop) = shifted_tab_move(&row, index, offset) else {
            return false;
        };
        self.move_tabs(drop);
        true
    }

    fn moves_tabs(&self) -> bool {
        !self.closing && self.capabilities.profile_tabs
    }

    /// The session tabs in order, each with its project.
    fn session_projects(&self) -> Vec<(HostSession, Option<ProjectId>)> {
        self.tabs
            .sessions()
            .iter()
            .map(|tab| self.session_project(tab))
            .collect()
    }

    fn session_project(&self, tab: &SessionTab) -> (HostSession, Option<ProjectId>) {
        (
            tab.session().clone(),
            self.current_project(tab).map(|project| project.id),
        )
    }

    /// Why the last tab move did not save, for the tab row's end.
    #[must_use]
    pub const fn tab_move_failure(&self) -> Option<&TabMoveFailure> {
        self.tab_move_failure.as_ref()
    }

    /// Lets a tab move's failure go once it faded.
    pub fn clear_tab_move_failure(&mut self, id: u64) {
        if self
            .tab_move_failure
            .as_ref()
            .is_some_and(|failure| failure.id == id)
        {
            self.tab_move_failure = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::local;

    fn project(id: &str) -> ProjectId {
        ProjectId::try_new(id.repeat(3)).unwrap()
    }

    /// Tabs named by `row`'s words, `name:PROJECT` or a bare name without a project.
    fn tabs(row: &str) -> Vec<(HostSession, Option<ProjectId>)> {
        row.split_whitespace()
            .map(|word| {
                let (name, project_id) = word
                    .split_once(':')
                    .map_or((word, None), |(name, id)| (name, Some(project(id))));
                (local(name), project_id)
            })
            .collect()
    }

    fn names(order: Option<Vec<HostSession>>) -> Option<String> {
        order.map(|order| {
            order
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        })
    }

    #[test]
    fn a_tab_drop_moves_tabs_within_their_places() {
        let row = tabs("a:A a-1:A b:B");
        let drop = MoveDesktopTabs::Tabs {
            project: project("A"),
            sessions: vec![row[1].0.clone(), row[0].0.clone()],
        };
        assert_eq!(names(moved_order(&row, &drop)).as_deref(), Some("a-1 a b"));
    }

    #[test]
    fn a_shifted_tab_moves_within_its_run_and_wraps_around_its_ends() {
        let row = tabs("x a:A a-1:A a-2:A b:B a-3:A");
        let shifted = |index, offset| {
            shifted_tab_move(&row, index, offset).and_then(|drop| match drop {
                MoveDesktopTabs::Tabs {
                    project: moved,
                    sessions,
                } => {
                    assert_eq!(moved, project("A"));
                    names(Some(sessions))
                }
                MoveDesktopTabs::Project { .. } => None,
            })
        };
        assert_eq!(shifted(1, 1).as_deref(), Some("a-1 a a-2"));
        assert_eq!(shifted(2, -1).as_deref(), Some("a-1 a a-2"));
        // Past either end of the run, the tab wraps to its other end.
        assert_eq!(shifted(3, 1).as_deref(), Some("a-2 a a-1"));
        assert_eq!(shifted(1, -1).as_deref(), Some("a-1 a-2 a"));
        assert_eq!(shifted(1, 5).as_deref(), Some("a-1 a-2 a"));
        assert_eq!(shifted(1, isize::MIN).as_deref(), Some("a-1 a a-2"));
        // A whole turn, a tab without a project, and the only tab of its run stay in place.
        assert_eq!(shifted(1, 3), None);
        assert_eq!(shifted(1, 0), None);
        assert_eq!(shifted(0, 1), None);
        assert_eq!(shifted(4, 1), None);
        assert_eq!(shifted(5, -1), None);
        assert_eq!(shifted(6, 1), None);
    }

    #[test]
    fn a_run_drop_moves_the_run_beside_its_neighbor_among_the_runs() {
        let row = tabs("a:A a-1:A b:B b-1:B x c:C");
        let moved = |id: &str, beside| {
            names(moved_order(
                &row,
                &MoveDesktopTabs::Project {
                    project: project(id),
                    beside,
                },
            ))
        };
        assert_eq!(
            moved("A", ProjectBeside::After(project("B"))).as_deref(),
            Some("b b-1 a a-1 x c")
        );
        // The tab without a project keeps its place among the runs.
        assert_eq!(
            moved("C", ProjectBeside::Before(project("A"))).as_deref(),
            Some("c a a-1 x b b-1")
        );
        assert_eq!(
            moved("A", ProjectBeside::After(project("C"))).as_deref(),
            Some("b b-1 c x a a-1")
        );
        assert_eq!(moved("A", ProjectBeside::After(project("D"))), None);
        assert_eq!(moved("D", ProjectBeside::After(project("A"))), None);
    }
}
