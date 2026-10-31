use mimux_wire::{
    claude_usage::ClaudeUsageReport,
    pb::{self, usage_service_server::UsageService},
};
use tonic::{Request, Response, Status};

use crate::{grpc::invalid_argument, state::AppState};

#[derive(Clone)]
pub(super) struct UsageApi {
    state: AppState,
}

impl UsageApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl UsageService for UsageApi {
    async fn report_claude_usage(
        &self,
        request: Request<pb::ReportClaudeUsageRequest>,
    ) -> Result<Response<pb::ReportClaudeUsageResponse>, Status> {
        let report = ClaudeUsageReport::try_from(request.into_inner())
            .map_err(|error| invalid_argument(error.field()))?;
        self.state.claude_usage.report(&report);
        Ok(Response::new(pb::ReportClaudeUsageResponse {}))
    }
}
