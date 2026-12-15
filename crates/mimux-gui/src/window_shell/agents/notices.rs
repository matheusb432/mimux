//! Why an agent's last answer, review, or resume, an open, or a reveal failed, shown for a while on
//! its row, its item's row, or the panel's own line.

use std::time::Duration;

use mimux_models::agents::{AgentKey, AgentTime};

use super::{AgentsPanel, app_items::AppItemKey, later};

/// How long a row shows why its answer failed.
const NOTICE_DURATION: Duration = Duration::from_secs(8);
/// Bounds the notices showing at once, each on its own row or the panel's line.
const NOTICES_MAX: usize = 16;

/// Why an agent's last answer, review, or resume, an open, or a reveal failed.
#[derive(Clone, Debug)]
pub(super) struct Notice {
    target: NoticeTarget,
    message: String,
    until: AgentTime,
}

/// Where a notice shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum NoticeTarget {
    /// The panel's own line, for an open that failed.
    Panel,
    Agent(AgentKey),
    Item(AppItemKey),
    /// A project's row in the Branches panel, for push and box sync notices.
    Branch(gtl_models::projects::catalogue::ProjectId),
    /// The Branches zone's own line, for Push all.
    Branches,
}

impl AgentsPanel {
    /// Drops the notice at `target`, leaving those elsewhere.
    pub(super) fn clear_notice(&mut self, target: &NoticeTarget) {
        self.notices.retain(|notice| notice.target != *target);
    }

    /// Shows `message` at `target` from `now`, in place of the notice there, and forgets the
    /// notices that expired.
    pub(super) fn show_notice(&mut self, target: NoticeTarget, message: String, now: AgentTime) {
        self.notices
            .retain(|notice| notice.target != target && notice.until > now);
        if self.notices.len() == NOTICES_MAX {
            self.notices.remove(0);
        }
        self.notices.push(Notice {
            target,
            message,
            until: later(now, NOTICE_DURATION),
        });
    }

    /// The failure shown at `now` at `target`.
    pub(super) fn notice_for(&self, target: &NoticeTarget, now: AgentTime) -> Option<String> {
        self.notices
            .iter()
            .find(|notice| notice.until > now && notice.target == *target)
            .map(|notice| notice.message.clone())
    }
}
