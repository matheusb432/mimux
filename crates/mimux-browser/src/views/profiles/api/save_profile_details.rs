use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, RpcError};
use mimux_models::{
    ProfileFileFilter, ProfileId, ProfileName,
    profiles::update::{ObservedChange, ProfileUpdate},
};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) enum ProfileDetailChange {
    Name(ObservedChange<ProfileName>),
    FileFilter(ProfileFileFilter),
}

#[derive(Clone)]
pub(crate) struct SaveProfileDetails {
    pub(crate) profile_id: ProfileId,
    pub(crate) changes: Vec<ProfileDetailChange>,
}

/// The changes saved, in order, and the one that failed, if any; none is tried after it.
pub(crate) struct SavedProfileDetails {
    pub(crate) saved: Vec<ProfileDetailChange>,
    pub(crate) failed: Option<(ProfileDetailChange, RequestError)>,
}

pub(crate) fn use_save_profile_details(
    on_result: impl Fn(&SavedProfileDetails) + 'static,
) -> Action<SaveProfileDetails, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SaveProfileDetails| {
        let grpc_client = grpc_client.clone();
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = save_profile_details(&grpc_client, input).await;
            on_result(&result);
            let mutated = match result.failed {
                Some((_, error)) if result.saved.is_empty() => Err(error),
                Some(_) | None => Ok(()),
            };
            reconcile_profile_queries_after_mutation(query_client, &mutated).await;
        }
    })
}

async fn save_profile_details(
    grpc_client: &MimuxClient,
    input: SaveProfileDetails,
) -> SavedProfileDetails {
    let mut saved = Vec::with_capacity(input.changes.len());
    for change in input.changes {
        match save_change(grpc_client, input.profile_id, &change).await {
            Ok(()) => saved.push(change),
            Err(error) => {
                return SavedProfileDetails {
                    saved,
                    failed: Some((change, error.into())),
                };
            }
        }
    }
    SavedProfileDetails {
        saved,
        failed: None,
    }
}

async fn save_change(
    grpc_client: &MimuxClient,
    profile_id: ProfileId,
    change: &ProfileDetailChange,
) -> Result<(), RpcError> {
    match change {
        ProfileDetailChange::Name(name) => {
            grpc_client
                .update_profile(&ProfileUpdate::rename(profile_id, name.clone()))
                .await
        }
        ProfileDetailChange::FileFilter(file_filter) => {
            grpc_client
                .set_profile_file_filter(profile_id, *file_filter)
                .await
        }
    }
}
