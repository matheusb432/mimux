//! Classifies requests whose connection closes before the server answers.

#![cfg(unix)]

use std::{
    convert::Infallible,
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use mimux_local_transport::{LocalEndpoint, LocalListener};
use pwf_client::{ClientError, PwfClient, pb};
use tonic::{body::Body, codegen::http, server::NamedService, transport::Server};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECTION_AGE_MAX: Duration = Duration::from_millis(200);

/// Accepts task RPCs and never answers them.
#[derive(Clone)]
struct UnansweringTaskService {
    arrived: Arc<tokio::sync::Notify>,
}

impl NamedService for UnansweringTaskService {
    const NAME: &'static str = "pwf.v1.TaskService";
}

impl tower::Service<http::Request<Body>> for UnansweringTaskService {
    type Response = http::Response<Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _request: http::Request<Body>) -> Self::Future {
        let arrived = Arc::clone(&self.arrived);
        Box::pin(async move {
            arrived.notify_one();
            std::future::pending().await
        })
    }
}

async fn unanswering_server()
-> anyhow::Result<(tempfile::TempDir, LocalEndpoint, Arc<tokio::sync::Notify>)> {
    let directory = tempfile::tempdir()?;
    let endpoint = LocalEndpoint::from_root(directory.path().join("runtime"))?;
    let listener = LocalListener::bind(&endpoint, TEST_TIMEOUT).await?;
    let arrived = Arc::new(tokio::sync::Notify::new());
    let service = UnansweringTaskService {
        arrived: Arc::clone(&arrived),
    };
    tokio::spawn(async move {
        let (incoming, _ownership) = listener.into_parts();
        Server::builder()
            .max_connection_age(CONNECTION_AGE_MAX)
            .max_connection_age_grace(Duration::from_millis(1))
            .add_service(service)
            .serve_with_incoming(incoming)
            .await
    });
    Ok((directory, endpoint, arrived))
}

#[tokio::test]
async fn interrupted_mutations_have_unknown_outcomes_and_interrupted_reads_wrote_nothing()
-> anyhow::Result<()> {
    let (_directory, endpoint, arrived) = unanswering_server().await?;
    let tasks = PwfClient::connect(&endpoint).await?.task();
    let mutation = tokio::spawn({
        let tasks = tasks.clone();
        async move {
            tasks
                .update_task(pb::UpdateTaskRequest {
                    id: "FOO-0001".into(),
                    ..Default::default()
                })
                .await
        }
    });
    tokio::time::timeout(TEST_TIMEOUT, arrived.notified()).await?;
    let error = tokio::time::timeout(TEST_TIMEOUT, mutation)
        .await??
        .unwrap_err();
    assert!(
        matches!(error, ClientError::OutcomeUnknown { .. }),
        "{error:?}"
    );

    let tasks = PwfClient::connect(&endpoint).await?.task();
    let error = tokio::time::timeout(
        TEST_TIMEOUT,
        tasks.get_task_record(pb::GetTaskRecordRequest {
            id: "FOO-0001".into(),
        }),
    )
    .await?
    .unwrap_err();
    assert!(matches!(error, ClientError::Unanswered(_)), "{error:?}");
    Ok(())
}
