use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::terminal_controls::{
    TerminalControlAppearance, TerminalControlAppearanceCatalog, TerminalControlOpacityBehavior,
    TerminalControlTarget, TerminalControlVariants, TerminalControls, TerminalControlsCatalogRead,
    TerminalControlsChanges, TerminalControlsId, TerminalControlsTitle,
};
use mimux_wire::pb;

use crate::{
    app::catalog_changes::catalog_query_options,
    shared::{
        error::log_error,
        grpc::{RequestError, settle_mutation},
    },
};

fn controls_query() -> QueryScopeLocal<(), Result<TerminalControlsCatalogRead, RequestError>> {
    QueryScopeLocal::new(list_controls).with_options(catalog_query_options())
}
fn control_appearances_query()
-> QueryScopeLocal<(), Result<TerminalControlAppearanceCatalog, RequestError>> {
    QueryScopeLocal::new(list_control_appearances).with_options(catalog_query_options())
}
pub(crate) fn invalidate_control_appearances() {
    expect_context::<QueryClient>().invalidate_query_scope(control_appearances_query());
}
pub(crate) fn use_controls() -> LocalResource<Result<TerminalControlsCatalogRead, RequestError>> {
    expect_context::<QueryClient>().local_resource(controls_query(), || ())
}
pub(crate) fn use_control_appearances()
-> LocalResource<Result<TerminalControlAppearanceCatalog, RequestError>> {
    expect_context::<QueryClient>().local_resource(control_appearances_query(), || ())
}
pub(crate) fn invalidate_controls() {
    expect_context::<QueryClient>().invalidate_query_scope(controls_query());
}
pub(crate) fn invalidate_terminal_control_scopes(query_client: QueryClient) {
    query_client.invalidate_query_scope(controls_query());
    query_client.invalidate_query_scope(control_appearances_query());
}
pub(super) async fn reload_controls() -> Result<TerminalControlsCatalogRead, RequestError> {
    let client = expect_context::<QueryClient>();
    client.invalidate_query_scope(controls_query());
    client.fetch_query_local(controls_query(), ()).await
}
pub(crate) async fn reload_control_appearances()
-> Result<TerminalControlAppearanceCatalog, RequestError> {
    let client = expect_context::<QueryClient>();
    invalidate_control_appearances();
    client
        .fetch_query_local(control_appearances_query(), ())
        .await
}
async fn list_control_appearances() -> Result<TerminalControlAppearanceCatalog, RequestError> {
    let response = expect_context::<MimuxClient>()
        .terminal_actions()
        .list_terminal_control_appearances(request(pb::ListTerminalControlAppearancesRequest {}))
        .await?
        .into_inner();
    TerminalControlAppearanceCatalog::try_from(response).map_err(|_| RequestError::InvalidResponse)
}
async fn list_controls() -> Result<TerminalControlsCatalogRead, RequestError> {
    let response = expect_context::<MimuxClient>()
        .terminal_actions()
        .list_terminal_controls(request(pb::ListTerminalControlsRequest {}))
        .await?
        .into_inner();
    TerminalControlsCatalogRead::try_from(response).map_err(|_| RequestError::InvalidResponse)
}
pub(super) async fn create_controls(
    client: &MimuxClient,
    title: &TerminalControlsTitle,
) -> Result<TerminalControlsId, RequestError> {
    let response = settle_mutation(
        client
            .terminal_actions()
            .create_terminal_controls(request(pb::CreateTerminalControlsRequest {
                title: title.to_string(),
                variants: Some((&TerminalControlVariants::default()).into()),
            }))
            .await,
        invalidate_controls,
    )?
    .into_inner();
    TerminalControlsId::try_new(response.terminal_controls_id)
        .map_err(|_| RequestError::InvalidResponse)
}
pub(super) async fn update_controls(
    client: &MimuxClient,
    saved: &TerminalControls,
    changes: &TerminalControlsChanges,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .update_terminal_controls(request(pb::UpdateTerminalControlsRequest {
                terminal_controls_id: *saved.id().as_ref(),
                expected_revision: *saved.revision().as_ref(),
                changes: Some(changes.into()),
            }))
            .await,
        invalidate_controls,
    )
    .map(drop)
}

pub(super) async fn update_control_appearance(
    client: &MimuxClient,
    appearance: TerminalControlAppearance,
    opacity_behavior: TerminalControlOpacityBehavior,
) -> Result<(), RequestError> {
    let target = Some(match appearance.target() {
        TerminalControlTarget::Widget(widget) => {
            pb::update_terminal_control_appearance_request::Target::Widget(widget.id().to_owned())
        }
        TerminalControlTarget::Action(id) => {
            pb::update_terminal_control_appearance_request::Target::TerminalActionId(*id.as_ref())
        }
    });
    client
        .terminal_actions()
        .update_terminal_control_appearance(request(pb::UpdateTerminalControlAppearanceRequest {
            target,
            expected_revision: *appearance.revision().as_ref(),
            opacity_behavior: i32::from(pb::TerminalControlOpacityBehavior::from(opacity_behavior)),
        }))
        .await?;
    // The save landed, so a failed refresh must not report a failed save.
    refresh_control_appearances().await;
    Ok(())
}

/// Reloads the appearance catalog, such as for the current revision after a conflicting save,
/// logging a failure for the caller that already reported its own.
pub(super) async fn refresh_control_appearances() {
    if let Err(error) = reload_control_appearances().await {
        log_error("reloading terminal control appearances failed", error);
    }
}
pub(super) async fn delete_controls(
    client: &MimuxClient,
    controls: &TerminalControls,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .delete_terminal_controls(request(pb::DeleteTerminalControlsRequest {
                terminal_controls_id: *controls.id().as_ref(),
                expected_revision: *controls.revision().as_ref(),
            }))
            .await,
        invalidate_controls,
    )
    .map(drop)
}
