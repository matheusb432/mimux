use leptos::prelude::*;
use mimux_client::{MimuxClient, request};
use mimux_models::ProfileCmdPalette;
use mimux_wire::v1::GetProfileCommandPaletteRequest;
use thiserror::Error;

use crate::{
    entities::profiles::api::query::{GetProfilesRequestError, use_get_profiles},
    shared::grpc::{EndpointApiError, endpoint_error, invalid_response},
};

pub(super) type GetProfileCmdPaletteRequestError = EndpointApiError;

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub(super) enum GetCmdPaletteActionsError {
    #[error("profiles could not be loaded: {0}")]
    Profiles(GetProfilesRequestError),
    #[error("the active profile command palette could not be loaded: {0}")]
    ProfileCmdPalette(GetProfileCmdPaletteRequestError),
}

pub(super) fn get_cmd_palette_actions()
-> LocalResource<Result<Option<ProfileCmdPalette>, GetCmdPaletteActionsError>> {
    let profiles_resource = use_get_profiles();
    let grpc_client = expect_context::<MimuxClient>();

    LocalResource::new(move || {
        let profiles = profiles_resource.get();
        let grpc_client = grpc_client.clone();
        async move {
            let Some(profiles) = profiles else {
                return Ok(None);
            };
            let profiles = profiles.map_err(GetCmdPaletteActionsError::Profiles)?;
            let Some(profile_name) = profiles.active_profile_name().cloned() else {
                return Ok(None);
            };
            let response = grpc_client
                .command_palette()
                .get_profile_command_palette(request(GetProfileCommandPaletteRequest {
                    profile_name: profile_name.as_str().to_owned(),
                }))
                .await
                .map_err(endpoint_error)
                .map_err(GetCmdPaletteActionsError::ProfileCmdPalette)?;
            let command_palette = response
                .into_inner()
                .command_palette
                .ok_or_else(|| GetCmdPaletteActionsError::ProfileCmdPalette(invalid_response()))?;
            let cmd_palette = command_palette
                .try_into()
                .map_err(|_| GetCmdPaletteActionsError::ProfileCmdPalette(invalid_response()))?;
            Ok(Some(cmd_palette))
        }
    })
}
