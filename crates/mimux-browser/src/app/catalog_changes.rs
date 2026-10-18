//! Reloads cached server catalogs after any client, including the CLI and desktop, changes them.

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_wire::pb::{WatchCatalogChangesRequest, WatchCatalogChangesResponse, stream_open};

use crate::{
    shared::{
        error::log_warning,
        foreground::{ForegroundContext, ForegroundGeneration},
        grpc::RequestError,
        streaming::Updates,
    },
    views::{
        profiles::api::query::invalidate_profile_queries_with_client,
        projects::api::query::invalidate_project_scopes,
        terminal::{
            terminal_actions::api::query::invalidate_terminal_action_scopes,
            terminal_layouts::{
                api::invalidate_terminal_setup_scopes,
                controls::api::invalidate_terminal_control_scopes,
            },
        },
    },
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 5_000;

/// Follows catalog changes while the page is visible. Every opening names each catalog, so
/// returning to the page or reconnecting reloads changes made while the stream was closed.
pub(crate) fn follow_catalog_changes() {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let foreground = expect_context::<ForegroundContext>();
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
        let generation = foreground.is_visible().then(|| foreground.generation());
        if previous == Some(generation) {
            return generation;
        }
        abort_stream(abort_handle);
        if generation.is_some() {
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let grpc_client = grpc_client.clone();
            spawn_local(async move {
                let watch = watch_catalog_changes(grpc_client, query_client);
                let _ = Abortable::new(watch, registration).await;
            });
        }
        generation
    });
    on_cleanup(move || abort_stream(abort_handle));
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

async fn watch_catalog_changes(grpc_client: MimuxClient, query_client: QueryClient) {
    let mut reconnect_delay_ms = STREAM_RECONNECT_DELAY_INITIAL_MS;
    loop {
        let updates = Updates::<WatchCatalogChangesResponse>::open(
            grpc_client.clone(),
            stream_open::Request::CatalogChanges(WatchCatalogChangesRequest {}),
        )
        .await;
        match updates {
            Ok(updates) => {
                reconnect_delay_ms = STREAM_RECONNECT_DELAY_INITIAL_MS;
                consume_catalog_changes(updates, query_client, &grpc_client).await;
            }
            Err(error) => log_warning(
                "opening catalog changes stream failed",
                RequestError::from(error),
            ),
        }
        TimeoutFuture::new(reconnect_delay_ms).await;
        reconnect_delay_ms = reconnect_delay_ms
            .saturating_mul(2)
            .min(STREAM_RECONNECT_DELAY_MAX_MS);
    }
}

async fn consume_catalog_changes(
    mut updates: Updates<WatchCatalogChangesResponse>,
    query_client: QueryClient,
    grpc_client: &MimuxClient,
) {
    loop {
        match updates.message().await {
            Ok(Some(changes)) => reload_changed_catalogs(query_client, grpc_client, changes),
            Ok(None) => return,
            Err(error) => {
                log_warning("catalog changes stream failed", RequestError::from(error));
                return;
            }
        }
    }
}

fn reload_changed_catalogs(
    query_client: QueryClient,
    grpc_client: &MimuxClient,
    changes: WatchCatalogChangesResponse,
) {
    // Profiles list only their visible member projects, so project changes reload them too.
    if changes.profiles || changes.projects {
        invalidate_profile_queries_with_client(query_client);
    }
    if changes.projects {
        invalidate_project_scopes(query_client, grpc_client);
    }
    if changes.terminal_configuration {
        invalidate_terminal_action_scopes(query_client);
        invalidate_terminal_setup_scopes(query_client);
        invalidate_terminal_control_scopes(query_client);
    }
}
