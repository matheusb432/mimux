//! Where a drop on the tab row leaves the window's session tabs, which the window shows at once
//! while the desktop saves the move, and why a move did not save.

use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_models::{HostSession, ProjectBeside, ProjectId, reorder_sessions_in_place};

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
