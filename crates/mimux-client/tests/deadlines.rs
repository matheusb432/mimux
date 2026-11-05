#![cfg(test)]

//! Sends native requests to a server that answers late and does not enforce `grpc-timeout`
//! itself, as Mimux's server does not, so the client's channel must end them.

use std::time::Duration;

use mimux_client::MimuxClient;
use mimux_wire::pb::{
    ReportClaudeUsageRequest, ReportClaudeUsageResponse,
    usage_service_server::{UsageService, UsageServiceServer},
};
use tonic::{Code, Request, Response, Status};

/// Answers after its delay.
struct Late(Duration);

#[tonic::async_trait]
impl UsageService for Late {
    async fn report_claude_usage(
        &self,
        _: Request<ReportClaudeUsageRequest>,
    ) -> Result<Response<ReportClaudeUsageResponse>, Status> {
        tokio::time::sleep(self.0).await;
        Ok(Response::new(ReportClaudeUsageResponse {}))
    }
}

async fn client(answer_delay: Duration) -> MimuxClient {
    let router =
        tonic::service::Routes::new(UsageServiceServer::new(Late(answer_delay))).into_axum_router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    MimuxClient::connect(format!("http://127.0.0.1:{port}"))
        .await
        .unwrap()
}

fn report(deadline: Duration) -> Request<ReportClaudeUsageRequest> {
    let mut request = Request::new(ReportClaudeUsageRequest::default());
    request.set_timeout(deadline);
    request
}

#[tokio::test]
async fn native_requests_end_at_their_deadline_or_succeed_within_it() {
    let late = client(Duration::from_secs(30)).await;
    let answer = tokio::time::timeout(
        Duration::from_secs(10),
        late.usage()
            .report_claude_usage(report(Duration::from_millis(200))),
    )
    .await;
    assert_eq!(answer.unwrap().unwrap_err().code(), Code::Cancelled);

    let prompt = client(Duration::from_millis(50)).await;
    prompt
        .usage()
        .report_claude_usage(report(Duration::from_secs(10)))
        .await
        .unwrap();
}
