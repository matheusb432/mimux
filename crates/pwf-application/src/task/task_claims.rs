//! Live, in-memory claims showing which agent is executing each task.
//!
//! Claims never touch task files: they exist only while their claimant keeps its claim stream
//! open, so a crashed agent cannot leave a task marked as running. Claims held on peer boxes
//! are shown beside this box's own for as long as replication follows each peer.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard, PoisonError},
};

use futures::channel::oneshot;
use pwf_models::{
    change::BoxName,
    claim::ClaimAgent,
    task::{TaskId, TaskTimestamp},
};
use pwf_wire::task::claim::{TaskClaim, TaskClaimRelease};

/// Distinguishes successive grants for one task so a replaced holder cannot release its successor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimToken(u64);

/// A granted claim; `released` resolves when the server ends it.
#[derive(Debug)]
pub struct ClaimGrant {
    pub claim: TaskClaim,
    pub token: ClaimToken,
    pub released: oneshot::Receiver<TaskClaimRelease>,
}

#[derive(Debug)]
pub enum ClaimOutcome {
    Granted(ClaimGrant),
    /// Another claimant keeps the task.
    Held(TaskClaim),
}

#[derive(Debug, thiserror::Error)]
#[error("pwf-server is stopping and accepts no new claims")]
pub struct ClaimsStoppedError;

#[derive(Default)]
pub struct TaskClaims {
    state: Mutex<ClaimsState>,
    local_change_listener: Option<Box<dyn Fn() + Send + Sync>>,
}

#[derive(Default)]
struct ClaimsState {
    held: BTreeMap<TaskId, HeldClaim>,
    peers: BTreeMap<BoxName, BTreeMap<TaskId, TaskClaim>>,
    next_token: u64,
    stopped: bool,
}

impl ClaimsState {
    /// Picks the claim every box shows for a task: the latest grant, so a takeover on any box
    /// wins, with ties settled by claimant so that boxes agree.
    fn shown(&self, task_id: &TaskId) -> Option<&TaskClaim> {
        let local = self.held.get(task_id).map(|holder| &holder.claim);
        let peers = self.peers.values().filter_map(|claims| claims.get(task_id));
        local
            .into_iter()
            .chain(peers)
            .max_by(|left, right| shown_order(left).cmp(&shown_order(right)))
    }

    fn task_ids(&self) -> BTreeSet<&TaskId> {
        self.held
            .keys()
            .chain(self.peers.values().flat_map(BTreeMap::keys))
            .collect()
    }
}

fn shown_order(claim: &TaskClaim) -> (TaskTimestamp, Option<&BoxName>, &ClaimAgent) {
    (
        claim.claimed_at,
        claim.claimant.box_name.as_ref(),
        &claim.claimant.agent,
    )
}

struct HeldClaim {
    claim: TaskClaim,
    token: ClaimToken,
    release: oneshot::Sender<TaskClaimRelease>,
}

/// Decides whether a request replaces the current holder.
fn replaces(holder: &TaskClaim, request: &TaskClaim, takeover: bool) -> bool {
    takeover && !holder.claimant.shares_session_with(&request.claimant)
}

impl TaskClaims {
    /// Calls `listener` after each change to this box's own claims, outside the registry lock.
    #[must_use]
    pub fn with_local_change_listener(listener: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::default(),
            local_change_listener: Some(Box::new(listener)),
        }
    }

    fn state(&self) -> MutexGuard<'_, ClaimsState> {
        // Every critical section leaves the map consistent, so a poisoned lock is still usable.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn local_changed(&self) {
        if let Some(listener) = &self.local_change_listener {
            listener();
        }
    }

    pub(crate) fn acquire(
        &self,
        claim: TaskClaim,
        takeover: bool,
    ) -> Result<ClaimOutcome, ClaimsStoppedError> {
        let outcome = self.acquire_locked(claim, takeover)?;
        if matches!(outcome, ClaimOutcome::Granted(_)) {
            self.local_changed();
        }
        Ok(outcome)
    }

    fn acquire_locked(
        &self,
        claim: TaskClaim,
        takeover: bool,
    ) -> Result<ClaimOutcome, ClaimsStoppedError> {
        let mut state = self.state();
        if state.stopped {
            return Err(ClaimsStoppedError);
        }
        let local = state.held.get(&claim.task_id).map(|holder| &holder.claim);
        if let Some(holder) = state
            .shown(&claim.task_id)
            .into_iter()
            .chain(local)
            .find(|holder| !replaces(holder, &claim, takeover))
        {
            return Ok(ClaimOutcome::Held(holder.clone()));
        }
        state.next_token += 1;
        let token = ClaimToken(state.next_token);
        let (release, released) = oneshot::channel();
        let replaced = state.held.insert(
            claim.task_id.clone(),
            HeldClaim {
                claim: claim.clone(),
                token,
                release,
            },
        );
        if let Some(replaced) = replaced {
            let _ = replaced
                .release
                .send(TaskClaimRelease::TakenOver(claim.clone()));
        }
        Ok(ClaimOutcome::Granted(ClaimGrant {
            claim,
            token,
            released,
        }))
    }

    /// Ends a claim whose claimant left; a successor that replaced it keeps its own claim.
    pub fn release(&self, task_id: &TaskId, token: ClaimToken) {
        let owned = {
            let mut state = self.state();
            let owned = state
                .held
                .get(task_id)
                .is_some_and(|holder| holder.token == token);
            if owned {
                state.held.remove(task_id);
            }
            owned
        };
        if owned {
            self.local_changed();
        }
    }

    /// Ends this box's claim on a task that was completed, cancelled, or removed.
    pub fn release_closed(&self, task_id: &TaskId) {
        let released = self.state().held.remove(task_id);
        if let Some(holder) = released {
            let _ = holder.release.send(TaskClaimRelease::TaskClosed);
            self.local_changed();
        }
    }

    /// Ends every claim and rejects new ones while the server shuts down.
    pub fn stop(&self) {
        let released = {
            let mut state = self.state();
            state.stopped = true;
            state.peers.clear();
            std::mem::take(&mut state.held)
        };
        let changed = !released.is_empty();
        for (_, holder) in released {
            let _ = holder.release.send(TaskClaimRelease::ServerStopping);
        }
        if changed {
            self.local_changed();
        }
    }

    /// Shows a peer's live claims in place of those it reported before.
    pub fn replace_peer(&self, peer: &BoxName, claims: BTreeMap<TaskId, TaskClaim>) {
        let mut state = self.state();
        if state.stopped {
            return;
        }
        if claims.is_empty() {
            state.peers.remove(peer);
        } else {
            state.peers.insert(peer.clone(), claims);
        }
    }

    /// Stops showing a peer's claims once replication no longer follows it.
    pub fn remove_peer(&self, peer: &BoxName) {
        self.state().peers.remove(peer);
    }

    /// Returns the claim shown for a task, whether this box or a peer holds it.
    #[must_use]
    pub fn get(&self, task_id: &TaskId) -> Option<TaskClaim> {
        self.state().shown(task_id).cloned()
    }

    /// Lists the shown claims of this box and its peers in task-ID order.
    #[must_use]
    pub fn list(&self) -> Vec<TaskClaim> {
        let state = self.state();
        state
            .task_ids()
            .into_iter()
            .filter_map(|task_id| state.shown(task_id).cloned())
            .collect()
    }

    /// Lists the claims this box holds, which are the ones it serves to its peers.
    #[must_use]
    pub fn list_local(&self) -> Vec<TaskClaim> {
        self.state()
            .held
            .values()
            .map(|holder| holder.claim.clone())
            .collect()
    }

    #[must_use]
    pub fn task_ids(&self) -> BTreeSet<TaskId> {
        self.state().task_ids().into_iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use pwf_models::session::SessionId;
    use pwf_wire::task::claim::Claimant;

    use super::*;

    fn claim(agent: &str, session: Option<&str>) -> TaskClaim {
        claim_at(agent, session, "2026-10-13T12:00:00-03:00")
    }

    fn claim_at(agent: &str, session: Option<&str>, claimed_at: &str) -> TaskClaim {
        TaskClaim {
            task_id: TaskId::try_new("PWF-0001").unwrap(),
            claimant: Claimant {
                agent: ClaimAgent::try_new(agent).unwrap(),
                box_name: None,
                session_id: session.map(|id| SessionId::try_new(id).unwrap()),
                conversation_id: None,
            },
            claimed_at: claimed_at.parse::<TaskTimestamp>().unwrap(),
        }
    }

    fn peer_claims(claim: &TaskClaim) -> BTreeMap<TaskId, TaskClaim> {
        BTreeMap::from([(claim.task_id.clone(), claim.clone())])
    }

    fn granted(outcome: ClaimOutcome) -> ClaimGrant {
        let granted = match outcome {
            ClaimOutcome::Granted(grant) => Some(grant),
            ClaimOutcome::Held(_) => None,
        };
        granted.unwrap()
    }

    #[test]
    fn a_held_task_is_reported_until_takeover_replaces_it() {
        let claims = TaskClaims::default();
        let mut first = granted(claims.acquire(claim("claude", None), false).unwrap());
        assert!(matches!(
            claims.acquire(claim("codex", None), false).unwrap(),
            ClaimOutcome::Held(holder) if holder.claimant.agent.as_ref() == "claude"
        ));
        let second = granted(claims.acquire(claim("codex", None), true).unwrap());
        assert!(matches!(
            first.released.try_recv(),
            Ok(Some(TaskClaimRelease::TakenOver(holder))) if holder.claimant.agent.as_ref() == "codex"
        ));
        claims.release(&first.claim.task_id, first.token);
        assert_eq!(
            claims.get(&second.claim.task_id),
            Some(second.claim.clone())
        );
        claims.release(&second.claim.task_id, second.token);
        assert_eq!(claims.list(), Vec::new());
    }

    #[test]
    fn takeover_never_replaces_a_holder_from_the_same_session() {
        let claims = TaskClaims::default();
        granted(claims.acquire(claim("claude", Some("s1")), true).unwrap());
        assert!(matches!(
            claims.acquire(claim("codex", Some("s1")), true).unwrap(),
            ClaimOutcome::Held(_)
        ));
    }

    #[test]
    fn peer_claims_show_beside_local_ones_until_the_peer_is_removed() {
        let claims = TaskClaims::default();
        let peer = BoxName::try_new("gus").unwrap();
        let remote = claim("codex", None);
        claims.replace_peer(&peer, peer_claims(&remote));
        assert!(matches!(
            claims.acquire(claim("claude", None), false).unwrap(),
            ClaimOutcome::Held(holder) if holder == remote
        ));
        assert_eq!(claims.list(), std::slice::from_ref(&remote));
        assert_eq!(claims.list_local(), []);

        claims.remove_peer(&peer);
        assert_eq!(claims.get(&remote.task_id), None);
        assert!(claims.task_ids().is_empty());
    }

    #[test]
    fn the_latest_claim_shows_on_every_box() {
        let claims = TaskClaims::default();
        let peer = BoxName::try_new("gus").unwrap();
        let earlier = claim_at("codex", None, "2026-10-13T11:00:00-03:00");
        claims.replace_peer(&peer, peer_claims(&earlier));
        let local = granted(claims.acquire(claim("claude", None), true).unwrap());
        assert_eq!(claims.get(&local.claim.task_id), Some(local.claim.clone()));

        let later = claim_at("codex", None, "2026-10-13T13:00:00-03:00");
        claims.replace_peer(&peer, peer_claims(&later));
        assert_eq!(claims.list(), [later]);
        assert_eq!(claims.list_local(), [local.claim]);
    }

    #[test]
    fn takeover_of_a_peer_claim_never_replaces_a_local_holder_from_the_same_session() {
        let claims = TaskClaims::default();
        let local = granted(claims.acquire(claim("claude", Some("s1")), false).unwrap());
        let later = claim_at("codex", None, "2026-10-13T13:00:00-03:00");
        claims.replace_peer(&BoxName::try_new("gus").unwrap(), peer_claims(&later));
        assert!(matches!(
            claims.acquire(claim("codex", Some("s1")), true).unwrap(),
            ClaimOutcome::Held(holder) if holder == local.claim
        ));
    }

    #[test]
    fn only_local_changes_reach_the_listener() {
        let changes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let claims = TaskClaims::with_local_change_listener({
            let changes = std::sync::Arc::clone(&changes);
            move || {
                changes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let count = || changes.load(std::sync::atomic::Ordering::SeqCst);
        let grant = granted(claims.acquire(claim("claude", None), false).unwrap());
        claims.acquire(claim("codex", None), false).unwrap();
        assert_eq!(count(), 1);
        claims.replace_peer(&BoxName::try_new("gus").unwrap(), BTreeMap::new());
        claims.release(&grant.claim.task_id, grant.token);
        claims.release(&grant.claim.task_id, grant.token);
        assert_eq!(count(), 2);
    }

    #[test]
    fn closing_and_stopping_notify_holders() {
        let claims = TaskClaims::default();
        let mut grant = granted(claims.acquire(claim("claude", None), false).unwrap());
        claims.release_closed(&grant.claim.task_id);
        assert!(matches!(
            grant.released.try_recv(),
            Ok(Some(TaskClaimRelease::TaskClosed))
        ));
        let mut grant = granted(claims.acquire(claim("claude", None), false).unwrap());
        claims.stop();
        assert!(matches!(
            grant.released.try_recv(),
            Ok(Some(TaskClaimRelease::ServerStopping))
        ));
        assert!(claims.acquire(claim("claude", None), false).is_err());
    }
}
