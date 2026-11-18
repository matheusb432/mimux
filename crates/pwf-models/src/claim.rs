//! Values describing who is executing a task right now.

use nutype::nutype;

use crate::change::{AttributionValueError, validate_attribution_value};

/// Names the agent holding a task claim, such as `claude` or `codex`.
#[nutype(
    sanitize(trim),
    validate(with = validate_attribution_value, error = AttributionValueError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr)
)]
pub struct ClaimAgent(String);

/// Identifies the agent conversation holding a task claim, such as Claude Code's session ID.
#[nutype(
    sanitize(trim),
    validate(with = validate_attribution_value, error = AttributionValueError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr)
)]
pub struct ConversationId(String);
