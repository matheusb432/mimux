//! The push sources the window holds a push for, so one source runs one push at a time: a
//! [`PushClaim`] holds its source from the click until it drops.

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use gtl_models::{paths::RepositoryRoot, viewer::ViewerTabId};

/// What a push comes from: a project's branch tip, or the commit a diff tab shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum PushSourceKey {
    Project(RepositoryRoot),
    Tab(ViewerTabId),
}

#[derive(Debug, Default)]
pub(super) struct PushClaims {
    held: Rc<RefCell<HashSet<PushSourceKey>>>,
}

impl PushClaims {
    /// Claims `key` for one push, or `None` while another claim holds it.
    #[must_use = "dropping the claim releases its source"]
    pub(super) fn claim(&self, key: PushSourceKey) -> Option<PushClaim> {
        if !self.held.borrow_mut().insert(key.clone()) {
            return None;
        }
        Some(PushClaim {
            held: Rc::clone(&self.held),
            key,
        })
    }

    pub(super) fn is_claimed(&self, key: &PushSourceKey) -> bool {
        self.held.borrow().contains(key)
    }
}

/// A push from one source, which releases the source when it drops.
#[derive(Debug)]
pub(super) struct PushClaim {
    held: Rc<RefCell<HashSet<PushSourceKey>>>,
    key: PushSourceKey,
}

impl Drop for PushClaim {
    fn drop(&mut self) {
        self.held.borrow_mut().remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_key() -> PushSourceKey {
        PushSourceKey::Project(RepositoryRoot::try_new("/work/example".into()).unwrap())
    }

    fn tab_key() -> PushSourceKey {
        PushSourceKey::Tab(ViewerTabId::try_new(1).unwrap())
    }

    #[test]
    fn a_second_claim_of_a_held_source_is_refused() {
        let claims = PushClaims::default();
        let _held = claims.claim(project_key()).unwrap();

        assert!(claims.claim(project_key()).is_none());
        assert!(claims.is_claimed(&project_key()));
    }

    #[test]
    fn dropping_a_claim_releases_its_source() {
        let claims = PushClaims::default();
        let held = claims.claim(tab_key()).unwrap();

        drop(held);

        assert!(!claims.is_claimed(&tab_key()));
        assert!(claims.claim(tab_key()).is_some());
    }

    #[test]
    fn a_project_claim_leaves_tabs_free() {
        let claims = PushClaims::default();
        let _project = claims.claim(project_key()).unwrap();

        assert!(!claims.is_claimed(&tab_key()));
        assert!(claims.claim(tab_key()).is_some());
    }
}
