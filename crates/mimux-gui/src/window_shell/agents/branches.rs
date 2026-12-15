//! The Branches panel's model: each project's branch state as the git module reports it, a row for
//! every project checked out on this machine, those with something to see first and the rest
//! marked up to date, and pushing one branch, or all of them once the owner confirmed what Push
//! all would push. It lives beside the Agents panel's model, whose requests and notices it shares.

use std::collections::BTreeSet;

use gtl_models::{
    git::{AheadBehind, BranchName, CommitCount, GitHead, RemoteName},
    paths::ProjectName,
    projects::{
        branches::{
            CheckoutHead, LinkedWorktrees, PeerSync, ProjectBranches, ProjectBranchesSnapshot,
            ProjectCheckout, RemoteBranch, RemoteDivergence, RemotePeerSync,
        },
        catalogue::ProjectId,
    },
    repository::{
        status::StatusChanges,
        worktree_status::{BaseDivergence, UpstreamBranch, UpstreamDivergence},
    },
};
use mimux_models::{agents::AgentTime, project::ProjectAppearance};

use super::{
    AgentOutcome, AgentRequest, AgentRequestKind, AgentsPanel, notices::NoticeTarget,
    requests::Pending,
};

/// How a push of one branch ended, as the git module reports it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BranchPushStatus {
    Pushed,
    /// Push all's dry run would push it.
    WouldPush,
    UpToDate,
    Skipped,
    Warned,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchPushResult {
    pub project: ProjectName,
    pub branch: Option<BranchName>,
    pub status: BranchPushStatus,
    /// Git's or the module's words for it.
    pub detail: String,
}

/// What Push all did, or would do in its dry run: each selected project's result, and the
/// projects push-all exclusions leave out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PushAllResults {
    pub results: Vec<BranchPushResult>,
    pub excluded: Vec<ProjectName>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) enum PushAllStage {
    #[default]
    Idle,
    /// The dry run is in flight.
    Planning,
    /// The owner reads what the dry run found, before pushing.
    Confirming(PushAllResults),
    Pushing,
}

/// What the panel keeps between redraws.
#[derive(Debug, Default)]
pub(super) struct BranchesFollowed {
    /// Absent until the git module sent its first state, and on a server without it.
    snapshot: Option<ProjectBranchesSnapshot>,
    pushing: BTreeSet<ProjectId>,
    push_all: PushAllStage,
}

/// What the panel draws.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BranchesView {
    /// Whether the git module sent its branch state yet.
    pub loaded: bool,
    /// Every project checked out on this machine: those with something to see first, then those
    /// up to date, each by name.
    pub rows: Vec<BranchRowView>,
    pub push_all: PushAllView,
    /// What the last Push all did, or why it could not.
    pub notice: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum PushAllView {
    /// No row has a branch to push.
    #[default]
    Hidden,
    Offered,
    /// The dry run or the pushes are in flight.
    Busy,
    Confirming {
        /// Such as `mimux main`, one per branch it pushes.
        pushes: Vec<String>,
        /// The projects push-all exclusions leave out.
        excluded: Vec<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchRowView {
    pub project: ProjectId,
    pub name: String,
    /// The project's icon and color, as its tabs draw them; filled in by the window.
    pub appearance: ProjectAppearance,
    /// The checked-out branch; absent while the head is detached or unreadable, which a mark says.
    pub branch: Option<String>,
    /// Whether the checkout has nothing to see, so the panel can draw it quieter.
    pub up_to_date: bool,
    /// What there is to see; empty while up to date.
    pub marks: Vec<BranchMark>,
    pub push: BranchPush,
    /// This box's override, or the server default when absent.
    pub box_sync: Option<bool>,
    pub box_sync_default: bool,
    pub box_sync_saving: bool,
    /// A push outcome or a failed change to box sync.
    pub notice: Option<String>,
    pub worktrees: Vec<WorktreeLineView>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BranchPush {
    Hidden,
    Offered,
    Pushing,
}

/// One fact about a branch, which the panel draws as status chips.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BranchMark {
    /// No branch is checked out.
    Detached,
    HeadUnreadable,
    /// Uncommitted changes: changed tracked files and untracked ones.
    Changes {
        tracked: u64,
        untracked: u64,
    },
    ChangesUnknown,
    /// Commits the branch has that the remote lacks, and the other way round, as of its last
    /// fetch.
    Remote {
        remote: RemoteLabel,
        ahead: u64,
        behind: u64,
    },
    /// The remote held no branch of this name at its last fetch.
    NotOnRemote(RemoteLabel),
    RemoteUnknown(RemoteLabel),
    /// The box sync holds the checkout `behind` commits behind the box named `peer` while it
    /// has uncommitted changes.
    HeldByChanges {
        peer: String,
        behind: u64,
    },
    /// The box sync holds the checkout because it and the box named `peer` each have commits
    /// the other lacks.
    HeldByDivergence {
        peer: String,
        ahead: u64,
        behind: u64,
    },
}

/// A remote as the sidebar names it: GitHub for `origin`, the other box by its name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteLabel {
    GitHub,
    Other(String),
}

impl RemoteLabel {
    fn new(remote: &RemoteName) -> Self {
        if *remote == RemoteName::origin() {
            Self::GitHub
        } else {
            Self::Other(remote.to_string())
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::GitHub => "GitHub",
            Self::Other(name) => name,
        }
    }
}

/// What a status chip says about a branch, which picks its color; declared from the most pressing.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ChipTone {
    /// No branch, or a state that could not be read.
    Problem,
    /// Uncommitted changes.
    Changes,
    /// Commits the branch lacks.
    Behind,
    /// Commits the branch has that a remote or its comparison branch lacks.
    Ahead,
    /// A remote with no branch of this name.
    Absent,
}

/// A short mark about a branch, such as `●3` or `↑2 ↓1 gus`, and the sentence its tooltip says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StatusChip {
    pub tone: ChipTone,
    pub label: String,
    pub tooltip: String,
}

impl StatusChip {
    fn new(tone: ChipTone, label: String, tooltip: String) -> Self {
        Self {
            tone,
            label,
            tooltip,
        }
    }
}

impl BranchMark {
    /// The chip that says the mark, such as `●3`, `↑2 ↓1 gus` or `not on GitHub`.
    #[must_use]
    pub fn chip(&self) -> StatusChip {
        match self {
            Self::Detached => StatusChip::new(
                ChipTone::Problem,
                "detached".to_owned(),
                "No branch is checked out: the head is detached".to_owned(),
            ),
            Self::HeadUnreadable => StatusChip::new(
                ChipTone::Problem,
                "unreadable".to_owned(),
                "Which branch is checked out could not be read".to_owned(),
            ),
            Self::Changes { tracked, untracked } => changes_chip(*tracked, *untracked),
            Self::ChangesUnknown => changes_unknown_chip(),
            Self::Remote {
                remote,
                ahead,
                behind,
            } => divergence_chip(*ahead, *behind, remote.as_str(), ", as of its last fetch"),
            Self::NotOnRemote(remote) => StatusChip::new(
                ChipTone::Absent,
                format!("not on {}", remote.as_str()),
                format!(
                    "{} had no branch of this name at its last fetch",
                    remote.as_str()
                ),
            ),
            Self::RemoteUnknown(remote) => StatusChip::new(
                ChipTone::Problem,
                format!("? {}", remote.as_str()),
                format!("How it compares with {} could not be read", remote.as_str()),
            ),
            Self::HeldByChanges { peer, behind } => StatusChip::new(
                ChipTone::Problem,
                format!("held {peer}"),
                format!(
                    "Box sync holds this checkout {} behind {peer} while it has uncommitted changes",
                    commits(*behind)
                ),
            ),
            Self::HeldByDivergence {
                peer,
                ahead,
                behind,
            } => StatusChip::new(
                ChipTone::Problem,
                format!("held {peer}"),
                format!(
                    "Box sync holds this checkout: it has {} {peer} lacks and {peer} has {} it lacks",
                    commits(*ahead),
                    commits(*behind)
                ),
            ),
        }
    }

    /// Whether the mark says something to see, rather than that all is in order.
    const fn needs_look(&self) -> bool {
        !matches!(
            self,
            Self::Remote {
                ahead: 0,
                behind: 0,
                ..
            }
        )
    }
}

/// A linked worktree with work in it, such as an agent's task branch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeLineView {
    pub branch: String,
    /// What it is compared with: the branch checked out in the primary checkout, or the
    /// comparison branch when no primary checkout holds a commit.
    pub base: String,
    pub base_divergence: BaseDivergence,
    pub upstream: UpstreamDivergence,
    pub changes: StatusChanges,
}

impl WorktreeLineView {
    /// Its commits against the base, its commits against its upstream or on no remote, and its
    /// changes, such as `↑1 ↓3 main`, `↑2 GitHub`, `↑4 local` and `●2`.
    #[must_use]
    pub fn chips(&self) -> Vec<StatusChip> {
        let base = &self.base;
        let mut chips = Vec::new();
        match self.base_divergence {
            BaseDivergence::Counted(counts) if counts == AheadBehind::default() => {}
            BaseDivergence::Counted(AheadBehind { ahead, behind }) => {
                chips.push(divergence_chip(count(ahead), count(behind), base, ""));
            }
            BaseDivergence::NoBase => {}
            BaseDivergence::Unavailable => chips.push(StatusChip::new(
                ChipTone::Problem,
                format!("? {base}"),
                format!("How it compares with {base} could not be read"),
            )),
        }
        chips.extend(upstream_chips(&self.upstream));
        match self.changes {
            StatusChanges::Clean => {}
            StatusChanges::Changed { tracked, untracked } => {
                chips.push(changes_chip(tracked.value(), untracked.value()));
            }
            StatusChanges::Unavailable => chips.push(changes_unknown_chip()),
        }
        chips
    }
}

/// Its commits against its upstream, such as `↑2 GitHub`, or, without a usable upstream, its
/// commits on no remote, such as `gone` and `↑4 local`.
fn upstream_chips(upstream: &UpstreamDivergence) -> Vec<StatusChip> {
    let local = |local_only: CommitCount| {
        (local_only != CommitCount::default()).then(|| {
            StatusChip::new(
                ChipTone::Ahead,
                format!("↑{local_only} local"),
                format!("{} on no remote", commits(count(local_only))),
            )
        })
    };
    match upstream {
        UpstreamDivergence::Tracked { counts, .. } if *counts == AheadBehind::default() => {
            Vec::new()
        }
        UpstreamDivergence::Tracked { upstream, counts } => vec![divergence_chip(
            count(counts.ahead),
            count(counts.behind),
            upstream_label(upstream).as_str(),
            &format!(" ({}), as of its last fetch", upstream.name),
        )],
        UpstreamDivergence::Gone {
            upstream,
            local_only,
        } => std::iter::once(StatusChip::new(
            ChipTone::Absent,
            "gone".to_owned(),
            format!("Its upstream {} no longer exists", upstream.name),
        ))
        .chain(local(*local_only))
        .collect(),
        UpstreamDivergence::NoUpstream { local_only } => local(*local_only).into_iter().collect(),
        UpstreamDivergence::Unavailable => vec![StatusChip::new(
            ChipTone::Problem,
            "? upstream".to_owned(),
            "How it compares with its upstream could not be read".to_owned(),
        )],
    }
}

/// GitHub or the other box for a remote upstream, or the branch's name for a local one.
fn upstream_label(upstream: &UpstreamBranch) -> RemoteLabel {
    upstream.remote.as_ref().map_or_else(
        || RemoteLabel::Other(upstream.name.to_string()),
        RemoteLabel::new,
    )
}

/// Such as `↑2 GitHub` or `↑2 ↓1 gus`, violet while it lacks commits and blue while it only
/// has commits `against` lacks; its tooltip says both counts and ends with `suffix`.
fn divergence_chip(ahead: u64, behind: u64, against: &str, suffix: &str) -> StatusChip {
    let mut parts = Vec::new();
    if ahead > 0 {
        parts.push(format!("{} not on {against}", commits(ahead)));
    }
    if behind > 0 {
        parts.push(format!("{} on {against} that it lacks", commits(behind)));
    }
    let arrows = match (ahead, behind) {
        (0, 0) => "=".to_owned(),
        (0, behind) => format!("↓{behind}"),
        (ahead, 0) => format!("↑{ahead}"),
        (ahead, behind) => format!("↑{ahead} ↓{behind}"),
    };
    let tooltip = if parts.is_empty() {
        format!("Level with {against}{suffix}")
    } else {
        format!("{}{suffix}", parts.join(", "))
    };
    StatusChip::new(
        if behind > 0 {
            ChipTone::Behind
        } else {
            ChipTone::Ahead
        },
        format!("{arrows} {against}"),
        tooltip,
    )
}

/// Such as `●3`, saying the changed and new files apart in its tooltip.
fn changes_chip(tracked: u64, untracked: u64) -> StatusChip {
    let tooltip = match (tracked, untracked) {
        (tracked, 0) => format!("{} uncommitted", files(tracked, "changed file")),
        (0, untracked) => format!("{} uncommitted", files(untracked, "new file")),
        (tracked, untracked) => format!(
            "{} and {} uncommitted",
            files(tracked, "changed file"),
            files(untracked, "new file")
        ),
    };
    StatusChip::new(
        ChipTone::Changes,
        format!("●{}", tracked + untracked),
        tooltip,
    )
}

fn changes_unknown_chip() -> StatusChip {
    StatusChip::new(
        ChipTone::Problem,
        "●?".to_owned(),
        "Its uncommitted changes could not be read".to_owned(),
    )
}

fn commits(count: u64) -> String {
    if count == 1 {
        "1 commit".to_owned()
    } else {
        format!("{count} commits")
    }
}

fn files(count: u64, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

const fn count(value: CommitCount) -> u64 {
    value.into_inner()
}

fn remote_mark(remote: &RemoteBranch) -> BranchMark {
    let label = RemoteLabel::new(&remote.remote);
    match remote.divergence {
        RemoteDivergence::Counted(AheadBehind { ahead, behind }) => BranchMark::Remote {
            remote: label,
            ahead: count(ahead),
            behind: count(behind),
        },
        RemoteDivergence::Missing => BranchMark::NotOnRemote(label),
        RemoteDivergence::Unavailable => BranchMark::RemoteUnknown(label),
    }
}

/// The chip for a peer the box sync holds the checkout back from, if it does.
fn held_mark(peer: &RemotePeerSync) -> Option<BranchMark> {
    let name = peer.remote.to_string();
    match peer.sync {
        PeerSync::HeldByChanges { behind } => Some(BranchMark::HeldByChanges {
            peer: name,
            behind: count(behind),
        }),
        PeerSync::HeldByDivergence { ahead, behind } => Some(BranchMark::HeldByDivergence {
            peer: name,
            ahead: count(ahead),
            behind: count(behind),
        }),
        PeerSync::Idle | PeerSync::FastForward { .. } => None,
    }
}

fn worktree_lines(linked: &LinkedWorktrees) -> Vec<WorktreeLineView> {
    linked
        .worktrees
        .iter()
        .map(|worktree| WorktreeLineView {
            branch: match &worktree.head {
                Some(GitHead::Branch(branch)) => branch.to_string(),
                Some(GitHead::Detached) => "detached".to_owned(),
                None => "unreadable".to_owned(),
            },
            base: linked.base.label(),
            base_divergence: worktree.base,
            upstream: worktree.upstream.clone(),
            changes: worktree.changes,
        })
        .collect()
}

/// The project's row, or `None` when its checkout is not on this machine.
fn project_row(
    project: &ProjectBranches,
    pushing: bool,
    box_sync_saving: bool,
) -> Option<BranchRowView> {
    let ProjectCheckout::Present {
        head,
        changes,
        linked,
    } = &project.checkout
    else {
        return None;
    };
    let mut marks = match changes {
        StatusChanges::Clean => Vec::new(),
        StatusChanges::Changed { tracked, untracked } => vec![BranchMark::Changes {
            tracked: tracked.value(),
            untracked: untracked.value(),
        }],
        StatusChanges::Unavailable => vec![BranchMark::ChangesUnknown],
    };
    let branch = match head {
        CheckoutHead::Branch { name, remotes } => {
            let peers = if project.box_sync.unwrap_or(project.box_sync_default) {
                project.checkout.peer_syncs()
            } else {
                Vec::new()
            };
            for remote in remotes {
                marks.push(remote_mark(remote));
                if let Some(peer) = peers.iter().find(|peer| peer.remote == remote.remote) {
                    marks.extend(held_mark(peer));
                }
            }
            Some(name.to_string())
        }
        CheckoutHead::Detached => {
            marks.insert(0, BranchMark::Detached);
            None
        }
        CheckoutHead::Unavailable => {
            marks.insert(0, BranchMark::HeadUnreadable);
            None
        }
    };
    let push_offered = head.pushable_to_origin();
    let worktrees = linked.as_ref().map_or_else(Vec::new, worktree_lines);
    marks.retain(BranchMark::needs_look);
    Some(BranchRowView {
        project: project.id.clone(),
        name: project.name.to_string(),
        appearance: ProjectAppearance::default(),
        branch,
        up_to_date: !project.checkout.needs_look(),
        box_sync: project.box_sync,
        box_sync_default: project.box_sync_default,
        box_sync_saving,
        marks,
        push: match (pushing, push_offered) {
            (true, _) => BranchPush::Pushing,
            (false, true) => BranchPush::Offered,
            (false, false) => BranchPush::Hidden,
        },
        notice: None,
        worktrees,
    })
}

fn push_line(result: &BranchPushResult) -> String {
    match &result.branch {
        Some(branch) => format!("{} {branch}", result.project),
        None => result.project.to_string(),
    }
}

/// What Push all did, in one line.
fn push_all_summary(results: &PushAllResults) -> String {
    let pushed = results
        .results
        .iter()
        .filter(|result| result.status == BranchPushStatus::Pushed)
        .count();
    let failed: Vec<_> = results
        .results
        .iter()
        .filter(|result| {
            matches!(
                result.status,
                BranchPushStatus::Failed | BranchPushStatus::Warned
            )
        })
        .map(|result| format!("{}: {}", result.project, result.detail))
        .collect();
    let pushed = match pushed {
        0 => "Pushed nothing".to_owned(),
        1 => "Pushed 1 branch".to_owned(),
        count => format!("Pushed {count} branches"),
    };
    if failed.is_empty() {
        pushed
    } else {
        format!("{pushed}; {}", failed.join("; "))
    }
}

impl BranchesFollowed {
    pub(super) fn observe(&mut self, snapshot: ProjectBranchesSnapshot) {
        self.snapshot = Some(snapshot);
    }
}

impl AgentsPanel {
    /// Takes the git module's latest branch state, whole.
    pub fn observe_branches(&mut self, snapshot: ProjectBranchesSnapshot) {
        self.branches.observe(snapshot);
    }

    fn box_sync_saving(&self, project: &ProjectId) -> bool {
        self.pending
            .values()
            .any(|pending| matches!(pending, Pending::UpdateBoxSync(id) if id == project))
    }

    pub(super) fn update_box_sync(
        &mut self,
        project: &ProjectId,
        enabled: Option<bool>,
    ) -> Option<AgentRequest> {
        if self.box_sync_saving(project) {
            return None;
        }
        self.clear_notice(&NoticeTarget::Branch(project.clone()));
        Some(self.request(
            Pending::UpdateBoxSync(project.clone()),
            AgentRequestKind::UpdateBoxSync {
                project: project.clone(),
                enabled,
            },
        ))
    }

    /// Pushes `project`'s branch to GitHub; `None` while it or Push all is pushing.
    pub fn push_branch(&mut self, project: &ProjectId) -> Option<AgentRequest> {
        if self.branches.pushing.contains(project)
            || self.branches.push_all == PushAllStage::Pushing
        {
            return None;
        }
        self.clear_notice(&NoticeTarget::Branch(project.clone()));
        self.branches.pushing.insert(project.clone());
        Some(self.request(
            Pending::PushBranch(project.clone()),
            AgentRequestKind::PushBranch(project.clone()),
        ))
    }

    /// Asks what Push all would push, which the panel then asks the owner to confirm; `None`
    /// while Push all is already under way.
    pub fn ask_push_all(&mut self) -> Option<AgentRequest> {
        if self.branches.push_all != PushAllStage::Idle {
            return None;
        }
        self.clear_notice(&NoticeTarget::Branches);
        self.branches.push_all = PushAllStage::Planning;
        Some(self.request(Pending::PlanPushAll, AgentRequestKind::PlanPushAll))
    }

    /// Pushes every branch Push all's confirmation listed; `None` unless it shows.
    pub fn confirm_push_all(&mut self) -> Option<AgentRequest> {
        if !matches!(self.branches.push_all, PushAllStage::Confirming(_)) {
            return None;
        }
        self.branches.push_all = PushAllStage::Pushing;
        Some(self.request(Pending::PushAll, AgentRequestKind::PushAll))
    }

    pub fn cancel_push_all(&mut self) {
        if matches!(self.branches.push_all, PushAllStage::Confirming(_)) {
            self.branches.push_all = PushAllStage::Idle;
        }
    }

    /// Lands a push request's reply at `now`.
    pub(super) fn land_push(&mut self, pending: Pending, outcome: AgentOutcome, now: AgentTime) {
        match (pending, outcome) {
            (Pending::PushBranch(project), outcome) => {
                self.branches.pushing.remove(&project);
                let message = match outcome {
                    AgentOutcome::Pushed(result) => match result.status {
                        BranchPushStatus::Pushed => format!("Pushed {}", push_line(&result)),
                        BranchPushStatus::UpToDate => "Already on GitHub".to_owned(),
                        _ => format!("Couldn't push: {}", result.detail),
                    },
                    AgentOutcome::Failed(message) => format!("Couldn't push: {message}"),
                    _ => return,
                };
                self.show_notice(NoticeTarget::Branch(project), message, now);
            }
            (Pending::PlanPushAll, AgentOutcome::PushedAll(plan)) => {
                let would_push = plan
                    .results
                    .iter()
                    .any(|result| result.status == BranchPushStatus::WouldPush);
                if would_push {
                    self.branches.push_all = PushAllStage::Confirming(plan);
                } else {
                    self.branches.push_all = PushAllStage::Idle;
                    self.show_notice(NoticeTarget::Branches, "Nothing to push".to_owned(), now);
                }
            }
            (Pending::PushAll, AgentOutcome::PushedAll(results)) => {
                self.branches.push_all = PushAllStage::Idle;
                self.show_notice(NoticeTarget::Branches, push_all_summary(&results), now);
            }
            (Pending::PlanPushAll | Pending::PushAll, outcome) => {
                self.branches.push_all = PushAllStage::Idle;
                let message = match outcome {
                    AgentOutcome::Failed(message) => message,
                    _ => "the server answered something else".to_owned(),
                };
                self.show_notice(
                    NoticeTarget::Branches,
                    format!("Couldn't push all: {message}"),
                    now,
                );
            }
            _ => {}
        }
    }

    /// What the Branches panel draws at `now`, with each row's default appearance.
    #[must_use]
    pub fn branches_view(&self, now: AgentTime) -> BranchesView {
        let Some(snapshot) = &self.branches.snapshot else {
            return BranchesView::default();
        };
        let mut rows: Vec<_> = snapshot
            .projects()
            .iter()
            .filter_map(|project| {
                let mut row = project_row(
                    project,
                    self.branches.pushing.contains(&project.id),
                    self.box_sync_saving(&project.id),
                )?;
                row.notice = self.notice_for(&NoticeTarget::Branch(project.id.clone()), now);
                Some(row)
            })
            .collect();
        rows.sort_by(|left, right| {
            (left.up_to_date, &left.name).cmp(&(right.up_to_date, &right.name))
        });
        let push_all = match &self.branches.push_all {
            PushAllStage::Idle if rows.iter().any(|row| row.push == BranchPush::Offered) => {
                PushAllView::Offered
            }
            PushAllStage::Idle => PushAllView::Hidden,
            PushAllStage::Planning | PushAllStage::Pushing => PushAllView::Busy,
            PushAllStage::Confirming(plan) => PushAllView::Confirming {
                pushes: plan
                    .results
                    .iter()
                    .filter(|result| result.status == BranchPushStatus::WouldPush)
                    .map(push_line)
                    .collect(),
                excluded: plan.excluded.iter().map(ToString::to_string).collect(),
            },
        };
        BranchesView {
            loaded: true,
            rows,
            push_all,
            notice: self.notice_for(&NoticeTarget::Branches, now),
        }
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::{git::GitRefName, repository::PathCount};

    use super::*;
    use crate::window_shell::agents::AgentReply;

    fn now() -> AgentTime {
        AgentTime::from_unix_micros(1_000_000)
    }

    fn id(raw: &str) -> ProjectId {
        ProjectId::try_new(raw.to_owned()).unwrap()
    }

    fn remote(name: &str, ahead: u64, behind: u64) -> RemoteBranch {
        RemoteBranch {
            remote: RemoteName::try_new(name.to_owned()).unwrap(),
            divergence: RemoteDivergence::Counted(AheadBehind {
                ahead: CommitCount::new(ahead),
                behind: CommitCount::new(behind),
            }),
        }
    }

    fn project(raw: &str, changes: StatusChanges, remotes: Vec<RemoteBranch>) -> ProjectBranches {
        ProjectBranches {
            id: id(raw),
            name: ProjectName::try_new(raw.to_lowercase()).unwrap(),
            box_sync: None,
            box_sync_default: true,
            checkout: ProjectCheckout::Present {
                head: CheckoutHead::Branch {
                    name: BranchName::try_new("main".to_owned()).unwrap(),
                    remotes,
                },
                changes,
                linked: None,
            },
        }
    }

    fn panel(projects: Vec<ProjectBranches>) -> AgentsPanel {
        let mut panel = AgentsPanel::default();
        panel.observe_branches(ProjectBranchesSnapshot::new(projects));
        panel
    }

    fn result(project: &str, status: BranchPushStatus, detail: &str) -> BranchPushResult {
        BranchPushResult {
            project: ProjectName::try_new(project.to_owned()).unwrap(),
            branch: Some(BranchName::try_new("main".to_owned()).unwrap()),
            status,
            detail: detail.to_owned(),
        }
    }

    #[test]
    fn every_checked_out_project_gets_a_row_and_those_with_something_to_see_lead() {
        let dirty = StatusChanges::Changed {
            tracked: PathCount::new(2),
            untracked: PathCount::new(1),
        };
        let panel = panel(vec![
            project(
                "CLN",
                StatusChanges::Clean,
                vec![remote("origin", 0, 0), remote("gus", 0, 0)],
            ),
            project("DRT", dirty, vec![remote("origin", 0, 0)]),
            project(
                "BHD",
                StatusChanges::Clean,
                vec![remote("origin", 0, 0), remote("gus", 0, 2)],
            ),
            ProjectBranches {
                id: id("GONE"),
                name: ProjectName::try_new("gone".to_owned()).unwrap(),
                box_sync: None,
                box_sync_default: false,
                checkout: ProjectCheckout::Absent,
            },
        ]);
        let view = panel.branches_view(now());
        assert!(view.loaded);
        let rows: Vec<_> = view
            .rows
            .iter()
            .map(|row| {
                (
                    row.project.to_string(),
                    row.up_to_date,
                    row.marks
                        .iter()
                        .map(|mark| mark.chip().label)
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("BHD".to_owned(), false, vec!["↓2 gus".to_owned()]),
                ("DRT".to_owned(), false, vec!["●3".to_owned()]),
                ("CLN".to_owned(), true, Vec::new()),
            ]
        );
        assert_eq!(view.push_all, PushAllView::Hidden);
    }

    #[test]
    fn a_checkout_the_box_sync_holds_gets_a_coral_chip_after_that_box_s_divergence() {
        let dirty = StatusChanges::Changed {
            tracked: PathCount::new(1),
            untracked: PathCount::new(0),
        };
        let panel = panel(vec![
            project(
                "CHG",
                dirty,
                vec![remote("origin", 0, 3), remote("tower", 0, 2)],
            ),
            project(
                "DIV",
                StatusChanges::Clean,
                vec![remote("tower", 1, 3), remote("origin", 0, 0)],
            ),
            project(
                "FFW",
                StatusChanges::Clean,
                vec![remote("origin", 0, 1), remote("tower", 0, 1)],
            ),
        ]);
        let chips: Vec<_> = panel
            .branches_view(now())
            .rows
            .iter()
            .map(|row| {
                (
                    row.project.to_string(),
                    row.marks
                        .iter()
                        .map(|mark| {
                            let chip = mark.chip();
                            (chip.label, chip.tone)
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            chips,
            vec![
                (
                    "CHG".to_owned(),
                    vec![
                        ("●1".to_owned(), ChipTone::Changes),
                        ("↓3 GitHub".to_owned(), ChipTone::Behind),
                        ("↓2 tower".to_owned(), ChipTone::Behind),
                        ("held tower".to_owned(), ChipTone::Problem),
                    ]
                ),
                (
                    "DIV".to_owned(),
                    vec![
                        ("↑1 ↓3 tower".to_owned(), ChipTone::Behind),
                        ("held tower".to_owned(), ChipTone::Problem),
                    ]
                ),
                (
                    "FFW".to_owned(),
                    vec![
                        ("↓1 GitHub".to_owned(), ChipTone::Behind),
                        ("↓1 tower".to_owned(), ChipTone::Behind),
                    ]
                ),
            ]
        );
    }

    #[test]
    fn peer_comparisons_survive_when_sync_is_off_but_held_chips_follow_effective_sync() {
        for (setting, default, held) in [
            (None, false, false),
            (Some(false), true, false),
            (Some(true), false, true),
        ] {
            let mut checkout = project("MAP", StatusChanges::Clean, vec![remote("peer", 1, 2)]);
            checkout.box_sync = setting;
            checkout.box_sync_default = default;
            let view = panel(vec![checkout]).branches_view(now());
            let row = &view.rows[0];
            assert!(!row.up_to_date);
            assert_eq!(row.marks[0].chip().label, "↑1 ↓2 peer");
            assert_eq!(row.marks.len(), if held { 2 } else { 1 });
        }
    }

    #[test]
    fn an_up_to_date_project_can_override_sync_either_way_and_return_to_the_default() {
        let mut checkout = project("MAP", StatusChanges::Clean, vec![]);
        let mut panel = panel(vec![checkout.clone()]);
        for enabled in [Some(false), Some(true), None] {
            let request = panel.update_box_sync(&checkout.id, enabled).unwrap();
            assert_eq!(
                request.kind,
                AgentRequestKind::UpdateBoxSync {
                    project: checkout.id.clone(),
                    enabled,
                }
            );
            assert!(panel.branches_view(now()).rows[0].box_sync_saving);
            assert!(panel.update_box_sync(&checkout.id, enabled).is_none());
            panel.reply(
                AgentReply {
                    id: request.id,
                    outcome: AgentOutcome::Done,
                },
                now(),
            );
            checkout.box_sync = enabled;
            panel.observe_branches(ProjectBranchesSnapshot::new(vec![checkout.clone()]));
            let row = &panel.branches_view(now()).rows[0];
            assert!(row.up_to_date);
            assert!(!row.box_sync_saving);
            assert_eq!(row.box_sync, enabled);
            assert!(row.box_sync_default);
        }
    }

    #[test]
    fn a_failed_sync_change_keeps_the_watched_setting_and_allows_retry() {
        let mut panel = panel(vec![project("MAP", StatusChanges::Clean, vec![])]);
        let request = panel.update_box_sync(&id("MAP"), Some(false)).unwrap();
        panel.reply(
            AgentReply {
                id: request.id,
                outcome: AgentOutcome::Failed("offline".to_owned()),
            },
            now(),
        );
        let row = &panel.branches_view(now()).rows[0];
        assert_eq!(row.box_sync, None);
        assert!(row.notice.as_ref().unwrap().contains("offline"));
        assert!(panel.update_box_sync(&id("MAP"), Some(false)).is_some());
        assert!(panel.branches_view(now()).rows[0].notice.is_none());
    }

    #[test]
    fn a_held_chip_says_in_words_why_the_box_sync_holds_the_checkout() {
        let by_changes = BranchMark::HeldByChanges {
            peer: "tower".to_owned(),
            behind: 1,
        };
        let by_divergence = BranchMark::HeldByDivergence {
            peer: "tower".to_owned(),
            ahead: 2,
            behind: 1,
        };
        assert_eq!(
            by_changes.chip().tooltip,
            "Box sync holds this checkout 1 commit behind tower while it has uncommitted changes"
        );
        assert_eq!(
            by_divergence.chip().tooltip,
            "Box sync holds this checkout: it has 2 commits tower lacks and tower has 1 commit it lacks"
        );
    }

    #[test]
    fn a_worktree_s_chips_count_its_commits_against_the_base_and_its_upstream() {
        let counts = |ahead, behind| AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        };
        let origin = |name: &str| UpstreamBranch {
            remote: Some(RemoteName::origin()),
            name: GitRefName::try_new(name).unwrap(),
        };
        let line = |base_divergence, upstream, changes| WorktreeLineView {
            branch: "feature".to_owned(),
            base: "main".to_owned(),
            base_divergence,
            upstream,
            changes,
        };
        let labels = |line: WorktreeLineView| {
            line.chips()
                .into_iter()
                .map(|chip| (chip.label, chip.tone))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(line(
                BaseDivergence::Counted(counts(2, 0)),
                UpstreamDivergence::Tracked {
                    upstream: origin("origin/feature"),
                    counts: counts(1, 0),
                },
                StatusChanges::Clean,
            )),
            [
                ("↑2 main".to_owned(), ChipTone::Ahead),
                ("↑1 GitHub".to_owned(), ChipTone::Ahead),
            ]
        );
        assert_eq!(
            labels(line(
                BaseDivergence::Counted(counts(0, 0)),
                UpstreamDivergence::Gone {
                    upstream: origin("origin/feature"),
                    local_only: CommitCount::new(3),
                },
                StatusChanges::Clean,
            )),
            [
                ("gone".to_owned(), ChipTone::Absent),
                ("↑3 local".to_owned(), ChipTone::Ahead),
            ]
        );
        assert_eq!(
            labels(line(
                BaseDivergence::Counted(counts(0, 1)),
                UpstreamDivergence::NoUpstream {
                    local_only: CommitCount::new(0),
                },
                StatusChanges::from_counts(PathCount::new(1), PathCount::new(0)),
            )),
            [
                ("↓1 main".to_owned(), ChipTone::Behind),
                ("●1".to_owned(), ChipTone::Changes),
            ]
        );
        assert_eq!(
            labels(line(
                BaseDivergence::Unavailable,
                UpstreamDivergence::Unavailable,
                StatusChanges::Clean,
            )),
            [
                ("? main".to_owned(), ChipTone::Problem),
                ("? upstream".to_owned(), ChipTone::Problem),
            ]
        );
    }

    #[test]
    fn push_is_offered_only_for_a_branch_github_lacks_commits_of_and_has_nothing_new_on() {
        let panel = panel(vec![
            project("AHD", StatusChanges::Clean, vec![remote("origin", 2, 0)]),
            project("DIV", StatusChanges::Clean, vec![remote("origin", 2, 1)]),
            project(
                "PEER",
                StatusChanges::Clean,
                vec![remote("origin", 0, 0), remote("gus", 3, 0)],
            ),
            project(
                "NEW",
                StatusChanges::Clean,
                vec![RemoteBranch {
                    remote: RemoteName::origin(),
                    divergence: RemoteDivergence::Missing,
                }],
            ),
        ]);
        let pushes: Vec<_> = panel
            .branches_view(now())
            .rows
            .iter()
            .map(|row| (row.project.to_string(), row.push))
            .collect();
        assert_eq!(
            pushes,
            vec![
                ("AHD".to_owned(), BranchPush::Offered),
                ("DIV".to_owned(), BranchPush::Hidden),
                ("NEW".to_owned(), BranchPush::Offered),
                ("PEER".to_owned(), BranchPush::Hidden),
            ]
        );
    }

    #[test]
    fn a_push_shows_while_it_runs_once_and_its_row_says_how_it_ended() {
        let mut panel = panel(vec![project(
            "AHD",
            StatusChanges::Clean,
            vec![remote("origin", 2, 0)],
        )]);
        let request = panel.push_branch(&id("AHD")).unwrap();
        assert_eq!(request.kind, AgentRequestKind::PushBranch(id("AHD")));
        assert!(panel.push_branch(&id("AHD")).is_none());
        assert_eq!(panel.branches_view(now()).rows[0].push, BranchPush::Pushing);
        panel.reply(
            AgentReply {
                id: request.id,
                outcome: AgentOutcome::Pushed(result(
                    "ahd",
                    BranchPushStatus::Failed,
                    "! [rejected] main -> main (fetch first)",
                )),
            },
            now(),
        );
        let row = &panel.branches_view(now()).rows[0];
        assert_eq!(row.push, BranchPush::Offered);
        assert_eq!(
            row.notice.as_deref(),
            Some("Couldn't push: ! [rejected] main -> main (fetch first)")
        );
    }

    #[test]
    fn push_all_lists_what_it_pushes_and_leaves_out_before_pushing_and_then_sums_up() {
        let mut panel = panel(vec![project(
            "AHD",
            StatusChanges::Clean,
            vec![remote("origin", 2, 0)],
        )]);
        assert_eq!(panel.branches_view(now()).push_all, PushAllView::Offered);
        assert!(panel.confirm_push_all().is_none());
        let planned = panel.ask_push_all().unwrap();
        assert_eq!(planned.kind, AgentRequestKind::PlanPushAll);
        assert_eq!(panel.branches_view(now()).push_all, PushAllView::Busy);
        panel.reply(
            AgentReply {
                id: planned.id,
                outcome: AgentOutcome::PushedAll(PushAllResults {
                    results: vec![
                        result("ahd", BranchPushStatus::WouldPush, "would push"),
                        result("cln", BranchPushStatus::UpToDate, "up to date"),
                    ],
                    excluded: vec![ProjectName::try_new("scratch".to_owned()).unwrap()],
                }),
            },
            now(),
        );
        assert_eq!(
            panel.branches_view(now()).push_all,
            PushAllView::Confirming {
                pushes: vec!["ahd main".to_owned()],
                excluded: vec!["scratch".to_owned()],
            }
        );
        let pushed = panel.confirm_push_all().unwrap();
        assert_eq!(pushed.kind, AgentRequestKind::PushAll);
        assert!(panel.push_branch(&id("AHD")).is_none());
        panel.reply(
            AgentReply {
                id: pushed.id,
                outcome: AgentOutcome::PushedAll(PushAllResults {
                    results: vec![
                        result("ahd", BranchPushStatus::Pushed, "main -> main"),
                        result("bad", BranchPushStatus::Failed, "remote hung up"),
                    ],
                    excluded: Vec::new(),
                }),
            },
            now(),
        );
        let view = panel.branches_view(now());
        assert_eq!(view.push_all, PushAllView::Offered);
        assert_eq!(
            view.notice.as_deref(),
            Some("Pushed 1 branch; bad: remote hung up")
        );
    }

    #[test]
    fn push_all_with_nothing_to_push_says_so_instead_of_asking() {
        let mut panel = panel(vec![project(
            "AHD",
            StatusChanges::Clean,
            vec![remote("origin", 2, 0)],
        )]);
        let planned = panel.ask_push_all().unwrap();
        panel.reply(
            AgentReply {
                id: planned.id,
                outcome: AgentOutcome::PushedAll(PushAllResults::default()),
            },
            now(),
        );
        let view = panel.branches_view(now());
        assert_eq!(view.push_all, PushAllView::Offered);
        assert_eq!(view.notice.as_deref(), Some("Nothing to push"));
    }

    #[test]
    fn the_panel_knows_whether_the_git_module_reported_yet() {
        assert!(!AgentsPanel::default().branches_view(now()).loaded);
        let reported = panel(Vec::new()).branches_view(now());
        assert!(reported.loaded);
        assert_eq!(reported.rows, Vec::<BranchRowView>::new());
    }
}
