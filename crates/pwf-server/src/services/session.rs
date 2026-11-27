use std::{pin::Pin, time::Duration};

use futures::Stream;
use pwf_application::{
    ports::{
        clock::Clock as _, confirmation::ConfirmationClientError,
        user_settings::UserSettingsLoadError,
    },
    task::session::{
        dispatch_confirmed_session::{self, DispatchConfirmedSessionError},
        plan_session,
        prepare_session::{PrepareSessionError, SessionPlanningClients},
    },
};
use pwf_infra::{
    session::{LocalProjectDirectoryClient, LocalProjectWorktrees},
    user_settings::TomlSettingsStore,
};
use pwf_models::session::{SessionId, SessionSetupId};
use pwf_wire::{
    pb,
    task::session::{
        GetSessionSetup, PlanSession, ReportSessionSetupFinished, ReportSessionSetupStarted,
        SessionDispatchPreflight,
    },
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};

use super::{
    confirmation::{GrpcConfirmationClient, confirmation_status},
    run_blocking_read,
    task::{resolve_task_project_status, task_mutation_status},
};
use crate::AppState;

const STREAM_BUFFER: usize = 4;

type ResponseStream<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send + 'static>>;

pub(crate) struct SessionGrpcService {
    state: AppState,
}

impl SessionGrpcService {
    pub(crate) fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl pb::session_service_server::SessionService for SessionGrpcService {
    async fn plan_session(
        &self,
        request: Request<pb::PlanSessionRequest>,
    ) -> Result<Response<pb::PlanSessionResponse>, Status> {
        let command = PlanSession::try_from(request.into_inner())?;
        let dry_run = run_blocking_read(&self.state, move |state| async move {
            plan_session::execute(
                &command,
                &state.store,
                &state.projects,
                &state.home,
                &session_planning_clients(&state),
            )
            .await
        })
        .await?
        .map_err(|error| prepare_session_status(&error))?;
        Ok(Response::new(dry_run.into()))
    }

    type DispatchSessionStream = ResponseStream<pb::DispatchSessionResponse>;

    async fn dispatch_session(
        &self,
        request: Request<Streaming<pb::DispatchSessionRequest>>,
    ) -> Result<Response<Self::DispatchSessionStream>, Status> {
        let mut inbound = request.into_inner();
        let start = next_start(&mut inbound).await?;
        let command = PlanSession::try_from(start)?;
        let session_id = new_session_id()?;
        let (outbound, receiver) = mpsc::channel(STREAM_BUFFER);
        let mut confirmation = GrpcConfirmationClient::new(
            &self.state,
            inbound,
            outbound.clone(),
            |preflight: SessionDispatchPreflight| pb::DispatchSessionResponse {
                value: Some(pb::dispatch_session_response::Value::Preflight(
                    preflight.into(),
                )),
            },
            |message| match message.value {
                Some(pb::dispatch_session_request::Value::Decision(decision)) => {
                    Ok(decision.confirmed)
                }
                Some(pb::dispatch_session_request::Value::Start(_)) | None => {
                    Err(ConfirmationClientError::UnexpectedMessage)
                }
            },
        );
        let state = self.state.clone();
        self.state.confirmation_streams.spawn(async move {
            let item = run_blocking_read(&state, {
                let session_id = session_id.clone();
                move |state| async move {
                    let result = dispatch_confirmed_session::execute(
                        &command,
                        &state.store,
                        &state.projects,
                        &state.home,
                        &session_planning_clients(&state),
                        &session_id,
                        &mut confirmation,
                    )
                    .await;
                    // Releases the task-writer guard before a slow frontend can hold it through
                    // delivery.
                    drop(confirmation);
                    result
                        .map(|result| pb::DispatchSessionResponse {
                            value: Some(pb::dispatch_session_response::Value::Result(
                                result.into(),
                            )),
                        })
                        .map_err(dispatch_confirmed_status)
                }
            })
            .await
            .and_then(std::convert::identity);
            deliver_dispatch_result(&outbound, item, &session_id).await;
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
    }

    async fn get_session_setup(
        &self,
        request: Request<pb::GetSessionSetupRequest>,
    ) -> Result<Response<pb::GetSessionSetupResponse>, Status> {
        let GetSessionSetup { task_id, wait } = request.into_inner().try_into()?;
        let setups = &self.state.session_setups;
        let setup =
            match tokio::time::timeout(wait.min(SETUP_WAIT_MAX), setups.wait_finished(&task_id))
                .await
            {
                Ok(setup) => setup,
                Err(_) => setups.get(&task_id),
            };
        Ok(Response::new(pb::GetSessionSetupResponse {
            setup: setup.map(Into::into),
        }))
    }

    async fn report_session_setup_started(
        &self,
        request: Request<pb::ReportSessionSetupStartedRequest>,
    ) -> Result<Response<pb::ReportSessionSetupStartedResponse>, Status> {
        let report = ReportSessionSetupStarted::try_from(request.into_inner())?;
        let started_at = self
            .state
            .clock
            .now()
            .map_err(|error| Status::internal(format!("reading the clock failed: {error}")))?;
        let start =
            self.state
                .session_setups
                .record_started(report, new_session_setup_id()?, started_at);
        Ok(Response::new(start.into()))
    }

    async fn report_session_setup_finished(
        &self,
        request: Request<pb::ReportSessionSetupFinishedRequest>,
    ) -> Result<Response<pb::ReportSessionSetupFinishedResponse>, Status> {
        let report = ReportSessionSetupFinished::try_from(request.into_inner())?;
        self.state.session_setups.record_finished(&report);
        Ok(Response::new(pb::ReportSessionSetupFinishedResponse {}))
    }
}

/// Bounds how long a setup read waits, staying inside the client's unary deadline.
const SETUP_WAIT_MAX: Duration = Duration::from_secs(15);

fn session_planning_clients(
    state: &AppState,
) -> SessionPlanningClients<LocalProjectDirectoryClient, TomlSettingsStore, LocalProjectWorktrees> {
    SessionPlanningClients::new(
        state.project_directory,
        state.user_settings.clone(),
        state.task_claims.clone(),
        LocalProjectWorktrees::default(),
    )
}

async fn next_start(
    inbound: &mut Streaming<pb::DispatchSessionRequest>,
) -> Result<pb::DispatchSessionStart, Status> {
    let message = inbound
        .message()
        .await?
        .ok_or_else(|| Status::invalid_argument("session stream requires a start message"))?;
    match message.value {
        Some(pb::dispatch_session_request::Value::Start(start)) => Ok(start),
        Some(pb::dispatch_session_request::Value::Decision(_)) | None => Err(
            Status::invalid_argument("session stream must start with start"),
        ),
    }
}

/// A frontend that left never learns its launch and starts nothing. Logs only the session ID
/// because the result carries the prompt.
async fn deliver_dispatch_result(
    outbound: &mpsc::Sender<Result<pb::DispatchSessionResponse, Status>>,
    item: Result<pb::DispatchSessionResponse, Status>,
    session_id: &SessionId,
) {
    if outbound.send(item).await.is_err() {
        tracing::warn!(
            session_id = session_id.as_ref(),
            "the frontend left before receiving its session dispatch result"
        );
    }
}

fn dispatch_confirmed_status(error: DispatchConfirmedSessionError) -> Status {
    match error {
        DispatchConfirmedSessionError::Prepare(error) => prepare_session_status(&error),
        DispatchConfirmedSessionError::Confirmation(error) => confirmation_status(&error),
        DispatchConfirmedSessionError::Mutation(error) => task_mutation_status(&error),
    }
}

fn prepare_session_status(error: &PrepareSessionError) -> Status {
    let message = error.to_string();
    match error {
        PrepareSessionError::UnknownSnippet { .. }
        | PrepareSessionError::UnknownAccount { .. }
        | PrepareSessionError::SessionContext(_) => Status::invalid_argument(message),
        PrepareSessionError::ResolveProject(error) => resolve_task_project_status(error),
        PrepareSessionError::TaskNotFound { .. } => Status::not_found(message),
        PrepareSessionError::Settings(UserSettingsLoadError::InvalidConfiguration(_))
        | PrepareSessionError::TaskNotActive { .. }
        | PrepareSessionError::InvalidTaskMetadata(_)
        | PrepareSessionError::NotLaunchable { .. }
        | PrepareSessionError::ProjectSourceMissing { .. }
        | PrepareSessionError::ProjectPathMissing { .. }
        | PrepareSessionError::InvalidProjectPath { .. }
        | PrepareSessionError::Worktree { .. }
        | PrepareSessionError::PromptTooLong { .. } => Status::failed_precondition(message),
        PrepareSessionError::Settings(UserSettingsLoadError::Adapter(_))
        | PrepareSessionError::ReadTask { .. }
        | PrepareSessionError::RenderThreadTitle(_) => Status::internal(message),
    }
}

fn new_session_setup_id() -> Result<SessionSetupId, Status> {
    SessionSetupId::try_new(uuid::Uuid::new_v4().simple().to_string())
        .map_err(|error| Status::internal(format!("generating a setup ID failed: {error}")))
}

fn new_session_id() -> Result<SessionId, Status> {
    SessionId::try_new(uuid::Uuid::new_v4().simple().to_string())
        .map_err(|error| Status::internal(format!("generating a session ID failed: {error}")))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{self, Write},
        sync::{Arc, Mutex},
    };

    use super::*;

    #[derive(Clone, Default)]
    struct CapturedLogs(Arc<Mutex<Vec<u8>>>);

    impl Write for CapturedLogs {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn an_undelivered_dispatch_result_is_logged_by_session_id_without_its_contents() {
        let logs = CapturedLogs::default();
        let writer = logs.clone();
        let _subscriber = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish(),
        );
        let (outbound, receiver) = mpsc::channel(1);
        drop(receiver);
        let item = Ok(pb::DispatchSessionResponse {
            value: Some(pb::dispatch_session_response::Value::Result(
                pb::DispatchedSession {
                    outcome: Some(pb::dispatched_session::Outcome::InlineLaunch(
                        pb::InlineLaunch {
                            launch: Some(pb::AgentLaunch {
                                prompt: "secret prompt".to_string(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )),
                },
            )),
        });

        let session_id = SessionId::try_new("session-7".to_string()).unwrap();
        deliver_dispatch_result(&outbound, item, &session_id).await;

        let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("session-7"), "{logs}");
        assert!(!logs.contains("secret prompt"), "{logs}");
    }
}
