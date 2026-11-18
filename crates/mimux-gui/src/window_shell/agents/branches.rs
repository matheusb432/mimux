//! The Agents sidebar's Branches zone, after the MUX-0490 choices: each project's branch state as
//! the git module reports it, a row for each project that has something to see, the rest counted
//! as up to date, and pushing one branch, or all of them once the owner confirmed what Push all
//! would push.

use std::collections::BTreeSet;

use gtl_models::{
    git::{AheadBehind, BranchName, CommitCount, GitHead, RemoteName},
    paths::ProjectName,
    projects::{
        branches::{
            CheckoutHead, LinkedWorktrees, ProjectBranches, ProjectBranchesSnapshot,
            ProjectCheckout, RemoteBranch, RemoteDivergence,
        },
        catalogue::ProjectId,
    },
    repository::status::StatusChanges,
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

/// What the zone keeps between redraws.
#[derive(Debug, Default)]
pub(super) struct BranchesFollowed {
    /// Absent until the git module sent its first state, and on a server without it.
    snapshot: Option<ProjectBranchesSnapshot>,
    folded: bool,
    pushing: BTreeSet<ProjectId>,
    push_all: PushAllStage,
}

/// What the zone draws.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BranchesView {
    /// Whether the zone shows at all: once the git module reported any project on this machine.
    pub shown: bool,
    pub open: bool,
    /// The projects with something to see, by project ID.
    pub rows: Vec<BranchRowView>,
    /// The projects on this machine with nothing to see.
    pub up_to_date: usize,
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
    /// The checked-out branch, or what the checkout has instead.
    pub branch: String,
    pub marks: Vec<BranchMark>,
    pub push: BranchPush,
    /// What the last push of this branch did, for a while.
    pub notice: Option<String>,
    pub worktrees: Vec<WorktreeLineView>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BranchPush {
    Hidden,
    Offered,
    Pushing,
}

/// One fact about a branch, as a short mark and the sentence its tooltip says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BranchMark {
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
}

/// A remote as the sidebar names it: GitHub for `origin`, the other box by its name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteLabel(String);

impl RemoteLabel {
    fn new(remote: &RemoteName) -> Self {
        if *remote == RemoteName::origin() {
            Self("GitHub".to_owned())
        } else {
            Self(remote.to_string())
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A label of the scenes' own, such as `GitHub` or `gus`.
    #[must_use]
    pub fn for_scene(label: &str) -> Self {
        Self(label.to_owned())
    }
}

impl BranchMark {
    /// Such as `●3`, `↑2 ↓1 GitHub` or `not on gus`.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Changes { tracked, untracked } => format!("●{}", tracked + untracked),
            Self::ChangesUnknown => "●?".to_owned(),
            Self::Remote {
                remote,
                ahead,
                behind,
            } => format!("{} {}", divergence_label(*ahead, *behind), remote.as_str()),
            Self::NotOnRemote(remote) => format!("not on {}", remote.as_str()),
            Self::RemoteUnknown(remote) => format!("? {}", remote.as_str()),
        }
    }

    #[must_use]
    pub fn tooltip(&self) -> String {
        match self {
            Self::Changes { tracked, untracked } => match (*tracked, *untracked) {
                (tracked, 0) => format!("{} uncommitted", files(tracked, "changed file")),
                (0, untracked) => format!("{} uncommitted", files(untracked, "new file")),
                (tracked, untracked) => format!(
                    "{} and {} uncommitted",
                    files(tracked, "changed file"),
                    files(untracked, "new file")
                ),
            },
            Self::ChangesUnknown => "Its uncommitted changes could not be read".to_owned(),
            Self::Remote {
                remote,
                ahead,
                behind,
            } => {
                let mut parts = Vec::new();
                if *ahead > 0 {
                    parts.push(format!("{} not on {}", commits(*ahead), remote.as_str()));
                }
                if *behind > 0 {
                    parts.push(format!("{} behind {}", commits(*behind), remote.as_str()));
                }
                format!("{}, as of its last fetch", parts.join(", "))
            }
            Self::NotOnRemote(remote) => {
                format!(
                    "{} had no branch of this name at its last fetch",
                    remote.as_str()
                )
            }
            Self::RemoteUnknown(remote) => {
                format!("How it compares with {} could not be read", remote.as_str())
            }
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
    /// The local branch it is compared with.
    pub comparison: String,
    /// Absent when the comparison could not be read.
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    pub changes: StatusChanges,
}

impl WorktreeLineView {
    /// Such as `↑4 main ●1`.
    #[must_use]
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        match (self.ahead, self.behind) {
            (Some(0), Some(0)) => {}
            (Some(ahead), Some(behind)) => {
                parts.push(format!(
                    "{} {}",
                    divergence_label(ahead, behind),
                    self.comparison
                ));
            }
            _ => parts.push(format!("? {}", self.comparison)),
        }
        match self.changes {
            StatusChanges::Clean => {}
            StatusChanges::Changed { tracked, untracked } => {
                parts.push(format!("●{}", tracked.value() + untracked.value()));
            }
            StatusChanges::Unavailable => parts.push("●?".to_owned()),
        }
        parts.join("  ")
    }
}

fn divergence_label(ahead: u64, behind: u64) -> String {
    match (ahead, behind) {
        (0, behind) => format!("↓{behind}"),
        (ahead, 0) => format!("↑{ahead}"),
        (ahead, behind) => format!("↑{ahead} ↓{behind}"),
    }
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

/// Whether Push can send the branch to GitHub: `origin` lacks commits it has and has none it
/// lacks, or lacks the branch.
fn pushable(remotes: &[RemoteBranch]) -> bool {
    remotes.iter().any(|remote| {
        remote.remote == RemoteName::origin()
            && match remote.divergence {
                RemoteDivergence::Counted(AheadBehind { ahead, behind }) => {
                    count(ahead) > 0 && count(behind) == 0
                }
                RemoteDivergence::Missing => true,
                RemoteDivergence::Unavailable => false,
            }
    })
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
            comparison: linked.comparison.to_string(),
            ahead: worktree.divergence.map(|counts| count(counts.ahead)),
            behind: worktree.divergence.map(|counts| count(counts.behind)),
            changes: worktree.changes,
        })
        .collect()
}

/// The project's row, or `None` when its checkout has nothing to see or is not on this machine.
fn project_row(project: &ProjectBranches, pushing: bool) -> Option<BranchRowView> {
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
    let (branch, push_offered, head_needs_look) = match head {
        CheckoutHead::Branch { name, remotes } => {
            marks.extend(remotes.iter().map(remote_mark));
            (name.to_string(), pushable(remotes), false)
        }
        CheckoutHead::Detached => ("detached".to_owned(), false, true),
        CheckoutHead::Unavailable => ("unreadable".to_owned(), false, true),
    };
    let worktrees = linked.as_ref().map_or_else(Vec::new, worktree_lines);
    let needs_look =
        head_needs_look || !worktrees.is_empty() || marks.iter().any(BranchMark::needs_look);
    if !needs_look && !pushing {
        return None;
    }
    marks.retain(BranchMark::needs_look);
    Some(BranchRowView {
        project: project.id.clone(),
        name: project.name.to_string(),
        appearance: ProjectAppearance::default(),
        branch,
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

    pub(super) fn toggle(&mut self) -> bool {
        self.folded = !self.folded;
        !self.folded
    }

    pub(super) const fn open(&self) -> bool {
        !self.folded
    }

    pub(super) const fn restore_open(&mut self, open: bool) {
        self.folded = !open;
    }
}

impl AgentsPanel {
    /// Takes the git module's latest branch state, whole.
    pub fn observe_branches(&mut self, snapshot: ProjectBranchesSnapshot) {
        self.branches.observe(snapshot);
    }

    /// Opens the Branches zone or folds it; returns whether it is open now.
    pub fn toggle_branches(&mut self) -> bool {
        self.branches.toggle()
    }

    #[must_use]
    pub const fn branches_open(&self) -> bool {
        self.branches.open()
    }

    /// Opens the Branches zone or folds it, as a previous launch left it.
    pub const fn restore_branches_open(&mut self, open: bool) {
        self.branches.restore_open(open);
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

    /// Asks what Push all would push, which the zone then asks the owner to confirm; `None`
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

    /// What the Branches zone draws at `now`.
    #[must_use]
    pub fn branches_view(&self, now: AgentTime) -> BranchesView {
        let Some(snapshot) = &self.branches.snapshot else {
            return BranchesView::default();
        };
        let present = snapshot
            .projects()
            .iter()
            .filter(|project| matches!(project.checkout, ProjectCheckout::Present { .. }))
            .count();
        let rows: Vec<_> = snapshot
            .projects()
            .iter()
            .filter_map(|project| {
                let mut row = project_row(project, self.branches.pushing.contains(&project.id))?;
                row.notice = self.notice_for(&NoticeTarget::Branch(project.id.clone()), now);
                Some(row)
            })
            .collect();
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
            shown: present > 0,
            open: self.branches.open(),
            up_to_date: present - rows.len(),
            rows,
            push_all,
            notice: self.notice_for(&NoticeTarget::Branches, now),
        }
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::repository::PathCount;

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
    fn only_projects_with_something_to_see_get_a_row_and_the_rest_count_as_up_to_date() {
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
                checkout: ProjectCheckout::Absent,
            },
        ]);
        let view = panel.branches_view(now());
        assert!(view.shown);
        assert_eq!(view.up_to_date, 1);
        let rows: Vec<_> = view
            .rows
            .iter()
            .map(|row| {
                (
                    row.project.to_string(),
                    row.marks.iter().map(BranchMark::label).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("BHD".to_owned(), vec!["↓2 gus".to_owned()]),
                ("DRT".to_owned(), vec!["●3".to_owned()]),
            ]
        );
        assert_eq!(view.push_all, PushAllView::Hidden);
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
    fn the_zone_stays_hidden_until_the_git_module_reports_a_project_here() {
        assert!(!AgentsPanel::default().branches_view(now()).shown);
        assert!(!panel(Vec::new()).branches_view(now()).shown);
    }
}
