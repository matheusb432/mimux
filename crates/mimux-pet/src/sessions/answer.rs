//! Opens the answer panel for one row's question, only while its session still asks that exact
//! question, as the pet's menu does.

use std::collections::BTreeMap;

use anyhow::Context;
use mimux_models::agents::AgentActivityRevision;

use crate::{
    ask,
    panel_window::place::Placement,
    report::{Report, SessionId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerOutcome {
    Opened,
    /// Answered elsewhere, replaced by another question, or the session ended.
    Gone,
}

/// Spawns `mimux-pet ask` for the question beside Clawd, while the latest `reports` still show it.
pub fn open_answer_panel(
    reports: &BTreeMap<SessionId, Report>,
    session_id: &SessionId,
    revision: AgentActivityRevision,
    placement: Option<Placement>,
) -> anyhow::Result<AnswerOutcome> {
    let is_pending = reports
        .get(session_id)
        .and_then(|report| report.question.as_ref())
        .is_some_and(|question| question.revision == revision);
    if !is_pending {
        return Ok(AnswerOutcome::Gone);
    }
    let child = ask::ask_command(session_id, revision, placement)
        .spawn()
        .context("could not start the answer panel")?;
    eprintln!(
        "opened the answer panel for session {} (process {})",
        session_id.as_str(),
        child.id()
    );
    Ok(AnswerOutcome::Opened)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    #[test]
    fn a_question_answered_meanwhile_opens_nothing() {
        let session_id = SessionId::parse("orchard-1").unwrap();
        let asking = crate::report::test_report(&serde_json::json!({
            "activity": {"kind": "working", "work": "asking"},
            "question": {
                "revision": 2,
                "sessionLabel": "orchard",
                "questions": [{
                    "question": "Which soil?",
                    "header": "Soil",
                    "multiSelect": false,
                    "options": [{"label": "Loam"}, {"label": "Clay"}],
                }],
            },
        }));
        let reports = BTreeMap::from([(session_id.clone(), asking)]);

        for revision in [1, 3] {
            assert_eq!(
                open_answer_panel(
                    &reports,
                    &session_id,
                    AgentActivityRevision::new(revision),
                    None
                )
                .unwrap(),
                AnswerOutcome::Gone
            );
        }
        assert_eq!(
            open_answer_panel(
                &BTreeMap::new(),
                &session_id,
                AgentActivityRevision::new(2),
                None
            )
            .unwrap(),
            AnswerOutcome::Gone
        );
    }
}
