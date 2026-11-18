mod confirmation;
pub(in crate::task) mod content;
mod diagnostics;
mod list;
mod session;
mod session_confirmation;
mod task_summary;

pub(super) use confirmation::{TaskMutationAction, render_mutation};
pub(super) use diagnostics::TITLE_NORMALIZED_NOTICE;
pub(super) use list::render_list;
pub(super) use session::{
    render_dry_run, render_missing_program, render_session_aborted, render_session_warnings,
};
pub(super) use session_confirmation::{render_session_confirmation, snippet_summary};
pub(super) use task_summary::{render_domain_task_identifier, render_task_summary};

/// Names a claimant as `agent@box`, or just the agent when its client sent no box name.
pub(super) fn claim_label(claim: &pwf_client::pb::TaskClaim) -> String {
    match &claim.box_name {
        Some(box_name) => format!("{}@{box_name}", claim.agent),
        None => claim.agent.clone(),
    }
}
