//! Moving one project within a profile's full project order, as dropping its run of tabs beside
//! another project's run asks.

use crate::ProjectId;

/// Where a moved project lands: right after its new neighbor, or right before it when the
/// project now leads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectBeside {
    After(ProjectId),
    Before(ProjectId),
}

impl ProjectBeside {
    #[must_use]
    pub const fn neighbor(&self) -> &ProjectId {
        match self {
            Self::After(neighbor) | Self::Before(neighbor) => neighbor,
        }
    }
}

/// `order` with `moved` placed right beside its neighbor, every other project keeping its
/// relative order; none unless both are distinct members of `order`.
#[must_use]
pub fn move_project_beside(
    order: &[ProjectId],
    moved: &ProjectId,
    beside: &ProjectBeside,
) -> Option<Vec<ProjectId>> {
    let neighbor = beside.neighbor();
    if neighbor == moved || !order.contains(moved) {
        return None;
    }
    let mut moved_order: Vec<ProjectId> = order
        .iter()
        .filter(|project| *project != moved)
        .cloned()
        .collect();
    let neighbor_index = moved_order.iter().position(|project| project == neighbor)?;
    let index = match beside {
        ProjectBeside::After(_) => neighbor_index + 1,
        ProjectBeside::Before(_) => neighbor_index,
    };
    moved_order.insert(index, moved.clone());
    Some(moved_order)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &str) -> Vec<ProjectId> {
        ids.split_whitespace()
            .map(|id| ProjectId::try_new(id.to_owned()).unwrap())
            .collect()
    }

    fn id(id: &str) -> ProjectId {
        ProjectId::try_new(id.to_owned()).unwrap()
    }

    #[test]
    fn a_moved_project_lands_right_beside_its_neighbor_and_the_rest_keep_their_order() {
        // ALP, GAM, and EPS have open tabs; BET and DEL have none.
        let order = ids("ALP BET GAM DEL EPS");
        assert_eq!(
            move_project_beside(&order, &id("ALP"), &ProjectBeside::After(id("GAM"))),
            Some(ids("BET GAM ALP DEL EPS"))
        );
        assert_eq!(
            move_project_beside(&order, &id("EPS"), &ProjectBeside::After(id("ALP"))),
            Some(ids("ALP EPS BET GAM DEL"))
        );
        assert_eq!(
            move_project_beside(&order, &id("GAM"), &ProjectBeside::Before(id("ALP"))),
            Some(ids("GAM ALP BET DEL EPS"))
        );
        assert_eq!(
            move_project_beside(&order, &id("ALP"), &ProjectBeside::After(id("EPS"))),
            Some(ids("BET GAM DEL EPS ALP"))
        );
    }

    #[test]
    fn a_move_beside_its_own_place_keeps_the_order() {
        let order = ids("ALP BET GAM");
        assert_eq!(
            move_project_beside(&order, &id("BET"), &ProjectBeside::After(id("ALP"))),
            Some(order.clone())
        );
        assert_eq!(
            move_project_beside(&order, &id("ALP"), &ProjectBeside::Before(id("BET"))),
            Some(order)
        );
    }

    #[test]
    fn missing_or_identical_projects_move_nothing() {
        let order = ids("ALP BET");
        assert_eq!(
            move_project_beside(&order, &id("GAM"), &ProjectBeside::After(id("ALP"))),
            None
        );
        assert_eq!(
            move_project_beside(&order, &id("ALP"), &ProjectBeside::Before(id("GAM"))),
            None
        );
        assert_eq!(
            move_project_beside(&order, &id("ALP"), &ProjectBeside::After(id("ALP"))),
            None
        );
    }
}
