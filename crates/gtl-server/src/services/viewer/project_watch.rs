use gtl_models::failure::{ErrorClass, Failure};
use gtl_wire::{
    proto, v1,
    viewer::projects::{ViewerProjectSelection, ViewerProjectStatusUpdate},
};
use tokio::sync::mpsc;
use tonic::Status;

use super::super::status::{private, status};
use crate::state::AppState;

type Sender = mpsc::Sender<Result<v1::WatchViewerResponse, Status>>;

const UPDATES_PER_PROJECT: usize = 2;

pub(super) fn spawn(
    state: AppState,
    selection: &ViewerProjectSelection,
    sender: Sender,
) -> Result<(), Status> {
    let admission = state
        .viewer_project_watch_requests
        .clone()
        .try_acquire_owned()
        .map_err(|_| status(&Failure::Busy))?;
    let (updates, mut received) = mpsc::channel(
        selection
            .ids()
            .len()
            .saturating_mul(UPDATES_PER_PROJECT)
            .max(1),
    );
    state
        .project_statuses
        .subscribe(selection.ids().to_vec(), updates)
        .map_err(|error| status(&error))?;
    tokio::spawn(async move {
        let _admission = admission;
        loop {
            tokio::select! {
                () = sender.closed() => break,
                update = received.recv() => {
                    let Some(update) = update else {
                        let _ = sender.try_send(Err(private(ErrorClass::Unavailable, "project status watch stopped")));
                        break;
                    };
                    if !forward(&state, &sender, update).await {
                        break;
                    }
                }
            }
        }
    });
    Ok(())
}

/// Returns whether the update reached the stream.
async fn forward(state: &AppState, sender: &Sender, update: ViewerProjectStatusUpdate) -> bool {
    let Ok(version) = state.viewer.version() else {
        return false;
    };
    sender
        .send(Ok(v1::WatchViewerResponse {
            version: version.value(),
            live_check: None,
            project_status: Some(proto::viewer::projects::encode_status_update(update)),
        }))
        .await
        .is_ok()
}
