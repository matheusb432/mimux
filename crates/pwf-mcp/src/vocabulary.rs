use pwf_client::pb;
use pwf_models::task::TaskId;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::ToolError;

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Tier {
    Low,
    Medium,
    High,
    Highest,
}

impl Tier {
    pub(crate) const fn priority(self) -> pb::PriorityTier {
        match self {
            Self::Low => pb::PriorityTier::Low,
            Self::Medium => pb::PriorityTier::Medium,
            Self::High => pb::PriorityTier::High,
            Self::Highest => pb::PriorityTier::Highest,
        }
    }

    pub(crate) const fn effort(self) -> pb::EffortTier {
        match self {
            Self::Low => pb::EffortTier::Low,
            Self::Medium => pb::EffortTier::Medium,
            Self::High => pb::EffortTier::High,
            Self::Highest => pb::EffortTier::Highest,
        }
    }
}

/// A tier, or `none` to remove it.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TierChange {
    Low,
    Medium,
    High,
    Highest,
    None,
}

impl TierChange {
    pub(crate) const fn tier(self) -> Option<Tier> {
        match self {
            Self::Low => Some(Tier::Low),
            Self::Medium => Some(Tier::Medium),
            Self::High => Some(Tier::High),
            Self::Highest => Some(Tier::Highest),
            Self::None => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    Active,
    Backlog,
    Done,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StatusFilter {
    Active,
    Backlog,
    Done,
    Cancelled,
    All,
}

impl StatusFilter {
    pub(crate) const fn wire(self) -> pb::TaskStatusFilter {
        match self {
            Self::Active => pb::TaskStatusFilter::Active,
            Self::Backlog => pb::TaskStatusFilter::Backlog,
            Self::Done => pb::TaskStatusFilter::Done,
            Self::Cancelled => pb::TaskStatusFilter::Cancelled,
            Self::All => pb::TaskStatusFilter::All,
        }
    }
}

pub(crate) fn status_label(status: i32) -> &'static str {
    match pb::TaskStatus::try_from(status) {
        Ok(pb::TaskStatus::Active) => "active",
        Ok(pb::TaskStatus::Backlog) => "backlog",
        Ok(pb::TaskStatus::Done) => "done",
        Ok(pb::TaskStatus::Cancelled) => "cancelled",
        Ok(pb::TaskStatus::Unspecified) | Err(_) => "unknown",
    }
}

pub(crate) fn priority_label(priority: i32) -> Option<&'static str> {
    match pb::PriorityTier::try_from(priority) {
        Ok(pb::PriorityTier::Low) => Some("low"),
        Ok(pb::PriorityTier::Medium) => Some("medium"),
        Ok(pb::PriorityTier::High) => Some("high"),
        Ok(pb::PriorityTier::Highest) => Some("highest"),
        Ok(pb::PriorityTier::Unspecified) | Err(_) => None,
    }
}

pub(crate) fn fold_choice(followup: bool) -> i32 {
    if followup {
        pb::TaskFoldChoice::Followup as i32
    } else {
        pb::TaskFoldChoice::Independent as i32
    }
}

/// Reports each group a mutation created on the way to the requested path.
pub(crate) fn push_created_groups(output: &mut String, groups: &[String]) {
    for group in groups {
        output.push_str("created group ");
        output.push_str(group);
        output.push('\n');
    }
}

/// Names a claimant as `agent@box`, or just the agent when its client sent no box name.
pub(crate) fn claim_label(claim: &pb::TaskClaim) -> String {
    match &claim.box_name {
        Some(box_name) => format!("{}@{box_name}", claim.agent),
        None => claim.agent.clone(),
    }
}

/// Accepts canonical, compact, and wikilink task IDs such as `PWF-0001`, `pwf1`, or `[[PWF-0001]]`.
pub(crate) fn task_id(raw: &str) -> Result<TaskId, ToolError> {
    raw.parse()
        .map_err(|_| ToolError::InvalidInput(format!("invalid task ID {raw:?}")))
}

pub(crate) fn task_ids(raw: &[String]) -> Result<Vec<String>, ToolError> {
    raw.iter()
        .map(|id| task_id(id).map(TaskId::into_string))
        .collect()
}
