//! The owner's pwf tasks as a listing of active tasks shows them, for picking tasks to start an
//! agent on, and the shorthand that adds one.

use std::{fmt, str::FromStr};

use thiserror::Error;

use crate::{agents::AgentTaskId, text::bounded_text};

pub mod search;

/// Bounds the body a listed task carries for previews.
pub const TRACKED_TASK_BODY_BYTES_MAX: usize = 64 * 1024;
const TRACKED_TASK_TITLE_CHARS_MAX: usize = 256;
const TRACKED_TASK_CLAIM_NAME_CHARS_MAX: usize = 64;
/// Holds pwf's deepest group path, eight names of up to 59 characters with their separators.
const TRACKED_TASK_GROUP_CHARS_MAX: usize = 480;
/// Holds many times the shorthand typed before a dispatch while staying under the 64 KiB one
/// request to pwf's server carries and the 128 KiB Linux passes in one command argument.
const TRACKED_TASK_SHORTHAND_BYTES_MAX: usize = 32 * 1024;
/// pwf's bound on a request ID.
const TRACKED_TASK_REQUEST_ID_BYTES_MAX: usize = 64;

/// The active tasks one listing read, and how many it left out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TrackedTaskListing {
    /// In the order pwf listed them.
    pub tasks: Vec<TrackedTask>,
    /// Listed tasks left out because a field did not parse, such as an effort pwf added later.
    pub skipped_task_count: u32,
}

/// One active pwf task.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTask {
    pub id: AgentTaskId,
    pub title: TrackedTaskTitle,
    pub effort: Option<TrackedTaskTier>,
    pub priority: Option<TrackedTaskTier>,
    pub created_on: jiff::civil::Date,
    /// Direct prerequisites, done ones included, which pwf counts as satisfied.
    pub blocked_by: Vec<AgentTaskId>,
    /// The agent running the task now; `None` when no agent claims it.
    pub claim: Option<TrackedTaskClaim>,
    /// The pwf group the task is in; `None` for an ungrouped task.
    pub group: Option<TrackedTaskGroup>,
    pub body: TrackedTaskBody,
}

bounded_text!(
    /// A task's title as pwf lists it.
    TrackedTaskTitle,
    TrackedTaskTitleError,
    TRACKED_TASK_TITLE_CHARS_MAX,
    "task titles are empty, unprintable, or too long"
);

bounded_text!(
    /// A pwf group's path, root first, such as `docs/api`, unique within its project.
    TrackedTaskGroup,
    TrackedTaskGroupError,
    TRACKED_TASK_GROUP_CHARS_MAX,
    "group paths are empty, unprintable, or too long"
);

impl TrackedTaskGroup {
    const SEPARATOR: char = '/';

    /// Whether `other` is this group or one nested within it.
    #[must_use]
    pub fn contains(&self, other: &Self) -> bool {
        other
            .0
            .strip_prefix(self.0.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(Self::SEPARATOR))
    }
}

/// An effort or priority tier, as pwf grades both.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TrackedTaskTier {
    Low,
    Medium,
    High,
    Highest,
}

impl TrackedTaskTier {
    /// From lowest to highest.
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Highest];

    /// How pwf spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Highest => "highest",
        }
    }
}

impl FromStr for TrackedTaskTier {
    type Err = TrackedTaskTierError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|tier| tier.as_str() == text)
            .ok_or(TrackedTaskTierError)
    }
}

impl fmt::Display for TrackedTaskTier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "tiers are one of {}",
    TrackedTaskTier::ALL.map(TrackedTaskTier::as_str).join(", ")
)]
pub struct TrackedTaskTierError;

/// A live claim on a task: an agent runs it now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTaskClaim {
    pub agent: TrackedTaskClaimAgent,
    /// `None` when pwf names no box.
    pub box_name: Option<TrackedTaskBoxName>,
}

bounded_text!(
    /// The agent holding a claim, as pwf names it, such as `claude`.
    TrackedTaskClaimAgent,
    TrackedTaskClaimAgentError,
    TRACKED_TASK_CLAIM_NAME_CHARS_MAX,
    "claim agents are empty, unprintable, or too long"
);

bounded_text!(
    /// The pwf box a claim was granted on, such as `tower`.
    TrackedTaskBoxName,
    TrackedTaskBoxNameError,
    TRACKED_TASK_CLAIM_NAME_CHARS_MAX,
    "box names are empty, unprintable, or too long"
);

/// A task's Markdown body, at most [`TRACKED_TASK_BODY_BYTES_MAX`] bytes, marked when a longer
/// body was cut to fit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTaskBody {
    text: String,
    cut: bool,
}

impl TrackedTaskBody {
    /// Keeps `text` whole when it fits, or else its longest start that fits and ends on a
    /// character boundary, marked cut.
    #[must_use]
    pub fn from_text(mut text: String) -> Self {
        let cut = text.len() > TRACKED_TASK_BODY_BYTES_MAX;
        if cut {
            text.truncate(text.floor_char_boundary(TRACKED_TASK_BODY_BYTES_MAX));
        }
        Self { text, cut }
    }

    /// A body as [`Self::from_text`] left it.
    ///
    /// # Errors
    ///
    /// Returns an error for text longer than [`TRACKED_TASK_BODY_BYTES_MAX`] bytes.
    pub fn try_new(text: String, cut: bool) -> Result<Self, TrackedTaskBodyError> {
        if text.len() > TRACKED_TASK_BODY_BYTES_MAX {
            return Err(TrackedTaskBodyError);
        }
        Ok(Self { text, cut })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether the task's body goes on past this text.
    #[must_use]
    pub const fn is_cut(&self) -> bool {
        self.cut
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("task bodies are at most {TRACKED_TASK_BODY_BYTES_MAX} bytes")]
pub struct TrackedTaskBodyError;

/// The task pwf would add from some shorthand, its body cut as a listed task's is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTaskDraft {
    pub title: TrackedTaskTitle,
    pub body: TrackedTaskBody,
}

/// What `pwf task add PROJECT SHORTHAND` takes, kept verbatim: a title, then body items after
/// ` / ` and section markers such as `/d`. pwf parses it; this type only bounds it to text a
/// command argument carries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTaskShorthand(String);

impl TrackedTaskShorthand {
    /// # Errors
    ///
    /// Returns an error for text that is blank, holds a NUL character, or is longer than the
    /// bound.
    pub fn try_new(text: String) -> Result<Self, TrackedTaskShorthandError> {
        if text.trim().is_empty() {
            return Err(TrackedTaskShorthandError::Blank);
        }
        if text.len() > TRACKED_TASK_SHORTHAND_BYTES_MAX {
            return Err(TrackedTaskShorthandError::TooLong);
        }
        if text.contains('\0') {
            return Err(TrackedTaskShorthandError::NulCharacter);
        }
        Ok(Self(text))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum TrackedTaskShorthandError {
    #[error("task shorthand needs a title")]
    Blank,
    #[error("task shorthand is at most {TRACKED_TASK_SHORTHAND_BYTES_MAX} bytes")]
    TooLong,
    #[error("task shorthand cannot hold a NUL character")]
    NulCharacter,
}

/// Names one attempt to add a task, so that pwf adds it at most once however often the attempt
/// is retried: 1 to 64 ASCII letters, digits, `-`, `_`, or `.`, as pwf takes it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TrackedTaskRequestId(String);

impl TrackedTaskRequestId {
    /// # Errors
    ///
    /// Returns an error for an ID outside pwf's request ID rules.
    pub fn try_new(id: String) -> Result<Self, TrackedTaskRequestIdError> {
        let is_id = (1..=TRACKED_TASK_REQUEST_ID_BYTES_MAX).contains(&id.len())
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
        if is_id {
            Ok(Self(id))
        } else {
            Err(TrackedTaskRequestIdError)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TrackedTaskRequestId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "request IDs are 1 to {TRACKED_TASK_REQUEST_ID_BYTES_MAX} ASCII letters, digits, '-', '_', or \
     '.'"
)]
pub struct TrackedTaskRequestIdError;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorthand_is_kept_verbatim_within_its_bound() {
        let typed = "  -e high fix / keep  spacing ".to_owned();
        assert_eq!(
            TrackedTaskShorthand::try_new(typed.clone()).map(|text| text.as_str().to_owned()),
            Ok(typed)
        );
        let fits = "a".repeat(TRACKED_TASK_SHORTHAND_BYTES_MAX);
        assert!(TrackedTaskShorthand::try_new(fits.clone()).is_ok());

        assert_eq!(
            TrackedTaskShorthand::try_new(format!("{fits}a")),
            Err(TrackedTaskShorthandError::TooLong)
        );
        assert_eq!(
            TrackedTaskShorthand::try_new(" \n\t".to_owned()),
            Err(TrackedTaskShorthandError::Blank)
        );
        assert_eq!(
            TrackedTaskShorthand::try_new("fix\0it".to_owned()),
            Err(TrackedTaskShorthandError::NulCharacter)
        );
    }

    #[test]
    fn a_group_contains_itself_and_its_nested_groups_only() {
        let group = |path: &str| TrackedTaskGroup::try_new(path.to_owned()).unwrap();
        let docs = group("docs");
        assert!(docs.contains(&group("docs")));
        assert!(docs.contains(&group("docs/api")));
        assert!(docs.contains(&group("docs/api/v2")));
        assert!(!docs.contains(&group("docs_site")));
        assert!(!docs.contains(&group("site/docs")));
        assert!(!group("docs/api").contains(&docs));
    }

    #[test]
    fn request_ids_follow_pwf_rules() {
        for id in ["7f3a9c", "retry-1.b_2", &"a".repeat(64)] {
            assert!(TrackedTaskRequestId::try_new(id.to_owned()).is_ok(), "{id}");
        }
        for id in ["", " retry", "retry/1", &"a".repeat(65)] {
            assert_eq!(
                TrackedTaskRequestId::try_new(id.to_owned()),
                Err(TrackedTaskRequestIdError),
                "{id}"
            );
        }
    }

    #[test]
    fn long_bodies_are_cut_on_a_character_boundary_and_say_so() {
        let fits = "a".repeat(TRACKED_TASK_BODY_BYTES_MAX);
        let body = TrackedTaskBody::from_text(fits.clone());
        assert_eq!((body.as_str(), body.is_cut()), (fits.as_str(), false));

        // The two-byte `é` straddles the bound, so the cut drops all of it.
        let straddling = format!("{}é tail", "a".repeat(TRACKED_TASK_BODY_BYTES_MAX - 1));
        let body = TrackedTaskBody::from_text(straddling);
        assert!(body.is_cut());
        assert_eq!(body.as_str(), "a".repeat(TRACKED_TASK_BODY_BYTES_MAX - 1));

        assert_eq!(
            TrackedTaskBody::try_new(format!("{fits}a"), true),
            Err(TrackedTaskBodyError)
        );
    }
}
