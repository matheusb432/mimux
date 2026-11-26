//! Reloads cached server catalogs after any client, including the CLI and desktop, changes them.

use std::{cell::Cell, rc::Rc};

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::{QueryClient, QueryOptions};
use mimux_client::MimuxClient;
use mimux_transport::Millis;
use mimux_wire::pb::{
    CatalogRevisions, WatchCatalogChangesRequest, WatchCatalogChangesResponse, stream_open,
};

use crate::{
    shared::{
        error::log_warning,
        foreground::{ForegroundContext, ForegroundGeneration, now_ms},
        grpc::RequestError,
        streaming::Updates,
        wire_contract::use_wire_contract_check,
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
/// While the stream stays down, as on plain LAN HTTP, catalogs reload this often instead.
const STREAM_DOWN_RELOAD_INTERVAL_MS: Millis = 30 * 60 * 1_000;

/// Caches reads of the catalogs that [`follow_catalog_changes`] reloads for the page's life:
/// they stay fresh until a response names their catalog, or a stream that stays down reloads
/// every catalog, so remounting a view or returning to the page reads none of them again.
pub(crate) fn catalog_query_options() -> QueryOptions {
    QueryOptions::new()
        .with_stale_time(std::time::Duration::MAX)
        .with_gc_time(std::time::Duration::MAX)
}

/// Follows catalog changes while the page is visible. Each opening sends the revisions the page
/// holds, so returning to the page or reconnecting reloads only catalogs changed meanwhile.
pub(crate) fn follow_catalog_changes() {
    let known = Rc::new(Cell::new(None::<CatalogRevisions>));
    let known = send_wrapper::SendWrapper::new(known);
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let foreground = expect_context::<ForegroundContext>();
    let request_wire_contract_check = use_wire_contract_check();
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
            let watch = watch_catalog_changes(
                grpc_client.clone(),
                query_client,
                Rc::clone(&known),
                Rc::clone(&request_wire_contract_check),
            );
            spawn_local(async move {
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

/// Reopens the stream with backoff; a frame this page cannot decode asks
/// `request_wire_contract_check` whether the server was updated, so a stale page reloads.
async fn watch_catalog_changes(
    grpc_client: MimuxClient,
    query_client: QueryClient,
    known: Rc<Cell<Option<CatalogRevisions>>>,
    request_wire_contract_check: Rc<dyn Fn()>,
) {
    let mut down_reload = StreamDownReload::new(now_ms());
    let mut backoff = crate::shared::streaming::reconnect_backoff::ReconnectBackoff::new(
        STREAM_RECONNECT_DELAY_INITIAL_MS,
        STREAM_RECONNECT_DELAY_MAX_MS,
    );
    loop {
        let updates = Updates::<WatchCatalogChangesResponse>::open(
            grpc_client.clone(),
            stream_open::Request::CatalogChanges(catalog_changes_request(known.get(), now_ms())),
        )
        .await;
        let open_ms = match updates {
            Ok(updates) => {
                let opened_at = crate::shared::foreground::now_ms();
                consume_catalog_changes(
                    updates,
                    query_client,
                    &grpc_client,
                    &known,
                    request_wire_contract_check.as_ref(),
                )
                .await;
                down_reload = StreamDownReload::new(now_ms());
                Some(crate::shared::foreground::now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                if error.code() == tonic::Code::DataLoss {
                    request_wire_contract_check();
                }
                log_warning(
                    "opening catalog changes stream failed",
                    RequestError::from(error),
                );
                if down_reload.due(now_ms()) {
                    reload_every_catalog(query_client, &grpc_client);
                }
                None
            }
        };
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

/// Names what the page holds: the revisions of the latest response it followed, or, before its
/// first response, how long ago the page started reading its catalogs.
fn catalog_changes_request(
    known: Option<CatalogRevisions>,
    page_age_ms: Millis,
) -> WatchCatalogChangesRequest {
    WatchCatalogChangesRequest {
        known,
        held_for_ms: known.is_none().then_some(page_age_ms),
    }
}

async fn consume_catalog_changes(
    mut updates: Updates<WatchCatalogChangesResponse>,
    query_client: QueryClient,
    grpc_client: &MimuxClient,
    known: &Cell<Option<CatalogRevisions>>,
    request_wire_contract_check: &dyn Fn(),
) {
    loop {
        match updates.message().await {
            Ok(Some(changes)) => {
                if changes.revisions.is_some() {
                    known.set(changes.revisions);
                }
                reload_changed_catalogs(query_client, grpc_client, changes);
            }
            Ok(None) => return,
            Err(error) => {
                if error.code() == tonic::Code::DataLoss {
                    request_wire_contract_check();
                }
                log_warning("catalog changes stream failed", RequestError::from(error));
                return;
            }
        }
    }
}

fn reload_every_catalog(query_client: QueryClient, grpc_client: &MimuxClient) {
    reload_changed_catalogs(
        query_client,
        grpc_client,
        WatchCatalogChangesResponse {
            profiles: true,
            projects: true,
            terminal_configuration: true,
            revisions: None,
        },
    );
}

/// When a page whose catalog stream stays down reloads its catalogs.
struct StreamDownReload {
    reload_at_ms: Millis,
}

impl StreamDownReload {
    const fn new(now_ms: Millis) -> Self {
        Self {
            reload_at_ms: now_ms.saturating_add(STREAM_DOWN_RELOAD_INTERVAL_MS),
        }
    }

    fn due(&mut self, now_ms: Millis) -> bool {
        if now_ms < self.reload_at_ms {
            return false;
        }
        *self = Self::new(now_ms);
        true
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_down_for_the_whole_interval_reloads_once_per_interval() {
        let mut reload = StreamDownReload::new(1_000);
        assert!(!reload.due(1_000 + STREAM_DOWN_RELOAD_INTERVAL_MS - 1));
        assert!(reload.due(1_000 + STREAM_DOWN_RELOAD_INTERVAL_MS));
        assert!(!reload.due(1_000 + STREAM_DOWN_RELOAD_INTERVAL_MS + 1));
        assert!(reload.due(1_000 + 2 * STREAM_DOWN_RELOAD_INTERVAL_MS));
    }

    #[test]
    fn a_page_claims_revisions_once_it_has_them_and_its_age_before() {
        let launch = catalog_changes_request(None, 1_500);
        assert_eq!(launch.known, None);
        assert_eq!(launch.held_for_ms, Some(1_500));
        let revisions = CatalogRevisions {
            epoch: 1,
            profiles: 2,
            projects: 3,
            terminal_configuration: 4,
        };
        let returning = catalog_changes_request(Some(revisions), 90_000);
        assert_eq!(returning.known, Some(revisions));
        assert_eq!(returning.held_for_ms, None);
    }
}
