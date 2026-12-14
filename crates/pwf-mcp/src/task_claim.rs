use std::sync::Arc;

use pwf_client::PwfClient;
use rmcp::{RoleServer, service::RequestContext};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    ToolError,
    claims::{ClaimHolder, ClaimResult, Claimant},
    vocabulary,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Task ID.
    id: String,
    /// Release this agent's claim instead.
    release: Option<bool>,
    /// Replace another agent's claim.
    takeover: Option<bool>,
}

pub(crate) async fn execute(
    client: Arc<PwfClient>,
    holder: &Arc<ClaimHolder>,
    claimant: Claimant,
    directory: Option<&std::path::Path>,
    parameters: Parameters,
    context: &RequestContext<RoleServer>,
) -> Result<String, ToolError> {
    let id = vocabulary::task_id(&parameters.id)?.into_string();
    if parameters.release.unwrap_or(false) {
        return Ok(if holder.release(&id).await {
            format!("{id} released\n")
        } else {
            format!("{id} is not claimed by this agent\n")
        });
    }
    if holder.holds(&id).await {
        return Ok(format!("{id} is already claimed by this agent\n"));
    }
    let takeover = parameters.takeover.unwrap_or(false);
    let base_commit = match directory {
        Some(directory) => crate::claims::current_commit(directory).await,
        None => None,
    };
    let claimed = holder
        .claim_with_base(client, id, claimant, takeover, base_commit, Some(context))
        .await?;
    Ok(match claimed {
        ClaimResult::Granted(claim) => format!(
            "{} claimed by {}\n",
            claim.task_id,
            vocabulary::claim_label(&claim)
        ),
        ClaimResult::Held(claim) => format!(
            "{} is claimed by {} since {}; pass takeover to replace it\n",
            claim.task_id,
            vocabulary::claim_label(&claim),
            claim.claimed_at
        ),
    })
}
