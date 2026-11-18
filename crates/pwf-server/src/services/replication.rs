use std::pin::Pin;

use pwf_application::replication::get_replica_state::{
    self, GetReplicaState, GetReplicaStateError,
};
use pwf_wire::{
    pb::{self, replication_service_server::ReplicationService},
    proto,
};
use tokio_stream::{Stream, wrappers::ReceiverStream};
use tonic::{Request, Response, Status};

use crate::AppState;

pub(crate) struct ReplicationGrpcService {
    state: AppState,
}

impl ReplicationGrpcService {
    pub(crate) fn new(state: AppState) -> Self {
        Self { state }
    }

    fn check_requester(&self, box_name: &str) -> Result<(), Status> {
        let requester = proto::replication::replica_requester(box_name)?;
        let config = self.state.replication.as_deref().ok_or_else(|| {
            Status::failed_precondition(GetReplicaStateError::NotConfigured.to_string())
        })?;
        if requester == *config.box_name() {
            return Err(Status::invalid_argument(
                GetReplicaStateError::OwnBox {
                    box_name: requester,
                }
                .to_string(),
            ));
        }
        Ok(())
    }
}

type WatchStream =
    Pin<Box<dyn Stream<Item = Result<pb::WatchReplicaChangesResponse, Status>> + Send>>;

#[tonic::async_trait]
impl ReplicationService for ReplicationGrpcService {
    async fn get_replica_state(
        &self,
        request: Request<pb::GetReplicaStateRequest>,
    ) -> Result<Response<pb::GetReplicaStateResponse>, Status> {
        let requester = proto::replication::replica_requester(&request.into_inner().box_name)?;
        get_replica_state::execute(
            GetReplicaState {
                requester: &requester,
                config: self.state.replication.as_deref(),
            },
            &self.state.replica,
        )
        .await
        .map(proto::replication::get_replica_state_response)
        .map(Response::new)
        .map_err(|error| match error {
            GetReplicaStateError::NotConfigured => Status::failed_precondition(error.to_string()),
            GetReplicaStateError::OwnBox { .. } => Status::invalid_argument(error.to_string()),
            GetReplicaStateError::Store(_) => {
                tracing::error!(error = %format!("{error:#}"), "reading replica state failed");
                Status::internal("reading replica state failed")
            }
        })
    }

    type WatchReplicaChangesStream = WatchStream;

    async fn watch_replica_changes(
        &self,
        request: Request<pb::WatchReplicaChangesRequest>,
    ) -> Result<Response<Self::WatchReplicaChangesStream>, Status> {
        self.check_requester(&request.into_inner().box_name)?;
        let receiver = crate::replication::watch(&self.state.replica_hub)?;
        Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
    }
}
