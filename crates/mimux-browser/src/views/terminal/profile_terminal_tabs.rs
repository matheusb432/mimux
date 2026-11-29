//! Project terminal-tab intent as seen by a profile and browser-runtime reconciliation.

use std::{collections::HashMap, rc::Rc};

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_router::NavigateOptions;
use mimux_client::{MimuxClient, request};
use mimux_models::{GatewayMachine, HostSession, ProfileId, ProfileTerminalTabs, ProjectId};
use mimux_transport::limits::{FOREGROUND_RECOVERY_TIMEOUT_MS, STREAM_CONNECTION_OPEN_TIMEOUT_MS};
use mimux_wire::pb::{
    CloseProfileTerminalTabsRequest, ErrorReason, OpenProfileTerminalTabRequest,
    WatchProfileTerminalTabsRequest, WatchProfileTerminalTabsResponse,
};

use super::{
    terminal_model::project_sessions::project_for_session,
    terminal_state::{TerminalSessions, TerminalSessionsContext},
};
use crate::{
    shared::{
        error::{log_error, log_warning},
        foreground::{ForegroundContext, ForegroundGeneration},
        grpc::RequestError,
        snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
        streaming::{
            held_feed::{FeedReceipt, HeldFeed},
            visible_feed::check_wire_contract_after,
        },
        unsaved_changes::use_guarded_navigate,
        wire_contract::use_wire_contract_check,
    },
    views::{
        profiles::api::query::use_get_active_profile, projects::api::query::use_list_projects,
    },
};

const PROFILE_TABS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("profile_tabs");
const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 5_000;

#[derive(Clone, Copy, PartialEq, Eq)]
struct TabsSubscriptionKey {
    profile_id: Option<ProfileId>,
    foreground_generation: ForegroundGeneration,
}

#[derive(Clone, Copy)]
pub(crate) struct ProfileTerminalTabsContext {
    tabs: RwSignal<Option<ProfileTerminalTabs>>,
    active_profile_id: RwSignal<Option<ProfileId>>,
    active_profile_loaded: RwSignal<bool>,
    project_selections: RwSignal<HashMap<(Option<ProfileId>, ProjectId), HostSession>>,
    held: HeldFeed,
}

impl ProfileTerminalTabsContext {
    fn track_project_selection(self, terminal_sessions: TerminalSessionsContext) {
        let projects = use_list_projects();
        Effect::new(move |_| {
            let profile_id = self.active_profile_id.get();
            if !self.active_profile_loaded.get()
                || self
                    .tabs
                    .with(|tabs| tabs.as_ref().map(ProfileTerminalTabs::profile_id))
                    != profile_id
            {
                return;
            }
            let open = terminal_sessions.sessions.with(TerminalSessions::names);
            let active = terminal_sessions
                .active_terminal
                .get()
                .filter(|active| open.contains(active));
            let selected = projects.with(|projects| {
                let active = active.as_ref()?;
                let catalog = projects.as_ref()?.as_ref().ok()?;
                let project = project_for_session(catalog, active)?;
                Some(((profile_id, project.id().clone()), active.clone()))
            });
            self.project_selections.maybe_update(|selections| {
                let previous_len = selections.len();
                prune_closed_selections(selections, profile_id, &open);
                selections.len() != previous_len
            });
            let Some((key, active)) = selected else {
                return;
            };
            if self
                .project_selections
                .with_untracked(|selections| selections.get(&key) == Some(&active))
            {
                return;
            }
            self.project_selections.update(|selections| {
                _ = selections.insert(key, active);
            });
        });
    }

    pub(in crate::views::terminal) fn remove_deleted_session(self, name: &HostSession) {
        self.held.forget();
        self.tabs.update(|tabs| {
            if let Some(tabs) = tabs {
                tabs.remove_session(name);
            }
        });
        self.project_selections
            .update(|selections| selections.retain(|_, selected| selected != name));
    }

    #[must_use]
    pub(crate) fn active_profile_loaded(self) -> bool {
        self.active_profile_loaded.get()
    }

    #[must_use]
    pub(crate) fn active_profile_id_untracked(self) -> Option<ProfileId> {
        self.active_profile_id.get_untracked()
    }

    #[must_use]
    pub(crate) fn tabs(self) -> Option<ProfileTerminalTabs> {
        let active_profile_id = self.active_profile_id.get();
        self.tabs
            .get()
            .filter(|tabs| Some(tabs.profile_id()) == active_profile_id)
    }

    #[must_use]
    pub(crate) fn tabs_untracked(self) -> Option<ProfileTerminalTabs> {
        let active_profile_id = self.active_profile_id.get_untracked();
        self.tabs
            .get_untracked()
            .filter(|tabs| Some(tabs.profile_id()) == active_profile_id)
    }

    #[must_use]
    pub(crate) fn project_selections(self) -> HashMap<ProjectId, HostSession> {
        let profile_id = self.active_profile_id.get();
        self.project_selections
            .with(|selections| selections_for_profile(profile_id, selections))
    }

    #[must_use]
    pub(crate) fn project_selections_untracked(self) -> HashMap<ProjectId, HostSession> {
        let profile_id = self.active_profile_id.get_untracked();
        self.project_selections
            .with_untracked(|selections| selections_for_profile(profile_id, selections))
    }

    #[must_use]
    pub(crate) fn project_id_for_session(self, session_name: &HostSession) -> Option<ProjectId> {
        self.tabs.with(|tabs| {
            tabs.as_ref()
                .and_then(|tabs| tabs.project_id_for_session(session_name))
                .cloned()
        })
    }

    #[must_use]
    pub(crate) fn replacement_after_close(
        self,
        active: &HostSession,
        closing: &[HostSession],
    ) -> Option<HostSession> {
        self.tabs.with_untracked(|tabs| {
            let tabs = tabs.as_ref()?;
            replacement_for_close(tabs, active, closing)
        })
    }
}

fn replacement_for_close(
    tabs: &ProfileTerminalTabs,
    active: &HostSession,
    closing: &[HostSession],
) -> Option<HostSession> {
    let active_project_id = tabs.project_id_for_session(active)?;
    tabs.tabs_for_project(active_project_id)
        .map(mimux_models::ProfileTerminalTab::session)
        .find(|session_name| !closing.contains(session_name))
        .cloned()
        .or_else(|| adjacent_remaining_tab(tabs, active, closing))
}

fn adjacent_remaining_tab(
    tabs: &ProfileTerminalTabs,
    active: &HostSession,
    closing: &[HostSession],
) -> Option<HostSession> {
    let remaining = tabs
        .tabs()
        .iter()
        .filter(|tab| !closing.contains(tab.session()))
        .collect::<Vec<_>>();
    let active_index = tabs.tabs().iter().position(|tab| tab.session() == active)?;
    remaining
        .get(active_index)
        .or_else(|| remaining.last())
        .map(|tab| tab.session().clone())
}

fn selections_for_profile(
    active_profile_id: Option<ProfileId>,
    selections: &HashMap<(Option<ProfileId>, ProjectId), HostSession>,
) -> HashMap<ProjectId, HostSession> {
    selections
        .iter()
        .filter(|((profile_id, _), _)| *profile_id == active_profile_id)
        .map(|((_, project_id), session_name)| (project_id.clone(), session_name.clone()))
        .collect()
}

fn prune_closed_selections(
    selections: &mut HashMap<(Option<ProfileId>, ProjectId), HostSession>,
    active_profile_id: Option<ProfileId>,
    open: &[HostSession],
) {
    selections.retain(|(profile_id, _), session_name| {
        *profile_id != active_profile_id || open.contains(session_name)
    });
}

pub(crate) fn provide_profile_terminal_tabs() {
    let context = ProfileTerminalTabsContext {
        tabs: RwSignal::new(None),
        active_profile_id: RwSignal::new(None),
        active_profile_loaded: RwSignal::new(false),
        project_selections: RwSignal::new(HashMap::new()),
        held: HeldFeed::new(),
    };
    provide_context(context);

    let grpc_client = expect_context::<MimuxClient>();
    let request_wire_contract_check = use_wire_contract_check();
    let terminal_sessions = expect_context::<TerminalSessionsContext>();
    let active_profile = use_get_active_profile();
    let stream_key = RwSignal::new(None::<TabsSubscriptionKey>);
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    let foreground = expect_context::<ForegroundContext>();
    let snapshot = expect_context::<SnapshotStore>();
    let workspace_routes = expect_context::<crate::app::WorkspaceRoutes>();
    let navigate = use_guarded_navigate();
    let navigate_to_picker = Callback::new(move |()| {
        navigate(
            "/",
            NavigateOptions {
                replace: true,
                ..NavigateOptions::default()
            },
        );
    });
    let navigate = use_guarded_navigate();
    let navigate_to_terminal = Callback::new(move |session_name: HostSession| {
        navigate(
            &workspace_routes.url(&session_name),
            NavigateOptions {
                replace: true,
                ..NavigateOptions::default()
            },
        );
    });

    context.track_project_selection(terminal_sessions);
    restore_saved_tabs(context, terminal_sessions, active_profile);

    Effect::new(move |_| {
        let foreground_generation = foreground.generation();
        if !foreground.is_visible() {
            abort_current_stream(abort_handle);
            stream_key.set(None);
            return;
        }
        let Some(profile_result) = active_profile.get() else {
            context.active_profile_loaded.set(false);
            return;
        };
        let Ok(profile) = profile_result else {
            context.active_profile_loaded.set(false);
            return;
        };
        let profile_id = profile.as_ref().map(mimux_models::Profile::id);
        context.active_profile_loaded.set(true);
        context.active_profile_id.set(profile_id);
        let key = TabsSubscriptionKey {
            profile_id,
            foreground_generation,
        };
        let previous_key = stream_key.get_untracked();
        if previous_key == Some(key) {
            return;
        }

        let foreground_recovery =
            previous_key.map_or_default(|key| key.foreground_generation) != foreground_generation;
        abort_current_stream(abort_handle);
        stream_key.set(Some(key));
        let Some(profile_id) = profile_id else {
            apply_no_profile(context, terminal_sessions, navigate_to_picker);
            return;
        };

        let (handle, registration) = AbortHandle::new_pair();
        abort_handle.set(Some(handle));
        let grpc_client = grpc_client.clone();
        let request_wire_contract_check = Rc::clone(&request_wire_contract_check);
        spawn_local(async move {
            let watch = TabsStream {
                grpc_client,
                request_wire_contract_check,
                profile_id,
                context,
                terminal_sessions,
                navigate_to_picker,
                navigate_to_terminal,
                snapshot,
            }
            .watch(foreground_recovery);
            let _ = Abortable::new(watch, registration).await;
        });
    });

    on_cleanup(move || abort_current_stream(abort_handle));
}

/// Opens the active profile's tabs as the snapshot saved them, so the rail draws them before the
/// tab stream answers, and saves them as they change.
fn restore_saved_tabs(
    context: ProfileTerminalTabsContext,
    terminal_sessions: TerminalSessionsContext,
    active_profile: crate::views::profiles::api::query::ActiveProfileMemo,
) {
    let snapshot = expect_context::<SnapshotStore>();
    let active_profile_id =
        untrack(|| crate::views::profiles::api::query::active_profile_id(active_profile));
    // The workspace snapshot names every tab's machine; one migrated from a box's own snapshot
    // names that box's sessions with no host.
    let legacy_machine = snapshot.legacy_machine();
    if let Some(tabs) = snapshot
        .restore::<mimux_wire::pb::ProfileTerminalTabs>(PROFILE_TABS_SNAPSHOT)
        .and_then(|tabs| ProfileTerminalTabs::try_from(tabs).ok())
        .map(|tabs| tabs.named_from(&legacy_machine))
        .filter(|tabs| Some(tabs.profile_id()) == active_profile_id)
    {
        terminal_sessions
            .sessions
            .update(|sessions| sessions.reconcile_profile_tabs(None, &tabs));
        context.tabs.set(Some(tabs));
    }
    snapshot.follow(
        PROFILE_TABS_SNAPSHOT,
        move || context.tabs.track(),
        move || {
            context
                .tabs
                .try_with_untracked(|tabs| {
                    tabs.as_ref().map(mimux_wire::pb::ProfileTerminalTabs::from)
                })
                .flatten()
        },
    );
}

fn abort_current_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

/// One profile's tab stream, reopened with backoff until its owner aborts it.
struct TabsStream {
    grpc_client: MimuxClient,
    /// Asks whether the server was updated when a frame or update cannot be decoded, so a stale
    /// page reloads instead of retrying forever.
    request_wire_contract_check: Rc<dyn Fn()>,
    profile_id: ProfileId,
    context: ProfileTerminalTabsContext,
    terminal_sessions: TerminalSessionsContext,
    navigate_to_picker: Callback<()>,
    navigate_to_terminal: Callback<HostSession>,
    snapshot: SnapshotStore,
}

impl TabsStream {
    async fn watch(self, foreground_recovery: bool) {
        let Self {
            grpc_client,
            request_wire_contract_check,
            profile_id,
            context,
            terminal_sessions,
            navigate_to_picker,
            navigate_to_terminal,
            snapshot,
        } = self;
        let mut backoff = crate::shared::streaming::reconnect_backoff::ReconnectBackoff::new(
            STREAM_RECONNECT_DELAY_INITIAL_MS,
            STREAM_RECONNECT_DELAY_MAX_MS,
        );
        let mut open_timeout_ms = if foreground_recovery {
            FOREGROUND_RECOVERY_TIMEOUT_MS
        } else {
            STREAM_CONNECTION_OPEN_TIMEOUT_MS
        };
        loop {
            let response = crate::shared::streaming::Updates::open_with_timeout(
                grpc_client.clone(),
                mimux_wire::pb::stream_open::Request::ProfileTabs(
                    WatchProfileTerminalTabsRequest {
                        profile_id: *profile_id.as_ref(),
                        held_fingerprint: context.held.request(&grpc_client),
                    },
                ),
                open_timeout_ms,
            )
            .await;
            open_timeout_ms = STREAM_CONNECTION_OPEN_TIMEOUT_MS;
            let open_ms = match response {
                Ok(response) => {
                    snapshot.refreshed(PROFILE_TABS_SNAPSHOT);
                    let opened_at = crate::shared::foreground::now_ms();
                    consume_tab_updates(
                        response,
                        request_wire_contract_check.as_ref(),
                        profile_id,
                        context,
                        terminal_sessions,
                        navigate_to_picker,
                        navigate_to_terminal,
                    )
                    .await;
                    Some(crate::shared::foreground::now_ms().saturating_sub(opened_at))
                }
                Err(error) => {
                    check_wire_contract_after(&error, request_wire_contract_check.as_ref());
                    log_warning(
                        "opening profile terminal tab stream failed",
                        RequestError::from(error),
                    );
                    None
                }
            };

            TimeoutFuture::new(backoff.delay_after(open_ms)).await;
        }
    }
}

async fn consume_tab_updates(
    mut updates: crate::shared::streaming::Updates<WatchProfileTerminalTabsResponse>,
    request_wire_contract_check: &dyn Fn(),
    profile_id: ProfileId,
    context: ProfileTerminalTabsContext,
    terminal_sessions: TerminalSessionsContext,
    navigate_to_picker: Callback<()>,
    navigate_to_terminal: Callback<HostSession>,
) {
    let gateway = updates.gateway().clone();
    loop {
        match updates.update().await {
            Ok(Some(update)) => {
                let unchanged = update.message.unchanged;
                if let FeedReceipt::Apply(update) =
                    context.held.receive(&gateway, update, unchanged)
                    && let Err(error) = handle_tab_update(
                        update,
                        &gateway,
                        profile_id,
                        context,
                        terminal_sessions,
                        navigate_to_picker,
                        navigate_to_terminal,
                    )
                {
                    request_wire_contract_check();
                    log_error("decoding profile terminal tab update failed", error);
                    return;
                }
            }
            Ok(None) => return,
            Err(error) => {
                check_wire_contract_after(&error, request_wire_contract_check);
                log_warning(
                    "profile terminal tab stream failed",
                    RequestError::from(error),
                );
                return;
            }
        }
    }
}

/// Applies `update` while it names the active profile; an error says the update does not decode.
fn handle_tab_update(
    update: WatchProfileTerminalTabsResponse,
    gateway: &GatewayMachine,
    profile_id: ProfileId,
    context: ProfileTerminalTabsContext,
    terminal_sessions: TerminalSessionsContext,
    navigate_to_picker: Callback<()>,
    navigate_to_terminal: Callback<HostSession>,
) -> Result<(), RequestError> {
    if context.active_profile_id_untracked() != Some(profile_id) {
        return Ok(());
    }
    let decoded = update
        .tabs
        .ok_or(RequestError::InvalidResponse)
        .and_then(|tabs| {
            ProfileTerminalTabs::try_from(tabs)
                .map(|tabs| tabs.named_from(gateway))
                .map_err(|_| RequestError::InvalidResponse)
        });
    match decoded {
        Ok(tabs) if tabs.profile_id() == profile_id => {
            apply_tabs(
                context,
                terminal_sessions,
                navigate_to_picker,
                navigate_to_terminal,
                tabs,
            );
            Ok(())
        }
        Ok(_) => {
            context.held.forget();
            log_error(
                "profile terminal tab stream returned another profile",
                RequestError::InvalidResponse,
            );
            Ok(())
        }
        Err(error) => {
            context.held.forget();
            Err(error)
        }
    }
}

fn apply_tabs(
    context: ProfileTerminalTabsContext,
    terminal_sessions: TerminalSessionsContext,
    navigate_to_picker: Callback<()>,
    navigate_to_terminal: Callback<HostSession>,
    tabs: ProfileTerminalTabs,
) {
    let previous = context.tabs.get_untracked();
    if previous.as_ref() == Some(&tabs) {
        return;
    }
    let previous_profile_id = previous.as_ref().map(ProfileTerminalTabs::profile_id);
    terminal_sessions
        .sessions
        .update(|sessions| sessions.reconcile_profile_tabs(previous_profile_id, &tabs));
    reconcile_active_terminal(
        previous.as_ref(),
        &tabs,
        context,
        terminal_sessions,
        navigate_to_picker,
        navigate_to_terminal,
    );
    context.tabs.set(Some(tabs));
}

fn apply_no_profile(
    context: ProfileTerminalTabsContext,
    terminal_sessions: TerminalSessionsContext,
    navigate_to_picker: Callback<()>,
) {
    let previous_profile_id = context
        .tabs
        .get_untracked()
        .as_ref()
        .map(ProfileTerminalTabs::profile_id);
    terminal_sessions
        .sessions
        .update(|sessions| sessions.reconcile_without_profile(previous_profile_id));
    context.held.forget();
    context.tabs.set(None);
    leave_removed_active_terminal(terminal_sessions, navigate_to_picker);
}

fn active_terminal_exists(
    terminal_sessions: TerminalSessionsContext,
    active: Option<&HostSession>,
) -> bool {
    terminal_sessions.sessions.with_untracked(|sessions| {
        active.is_none_or(|session_name| sessions.find(session_name).is_some())
    })
}

fn leave_removed_active_terminal(
    terminal_sessions: TerminalSessionsContext,
    navigate_to_picker: Callback<()>,
) {
    let active = terminal_sessions.active_terminal.get_untracked();
    if active_terminal_exists(terminal_sessions, active.as_ref()) {
        return;
    }
    terminal_sessions.active_terminal.set(None);
    terminal_sessions.missing_session_dialog.dismiss();
    navigate_to_picker.run(());
}

fn reconcile_active_terminal(
    previous: Option<&ProfileTerminalTabs>,
    tabs: &ProfileTerminalTabs,
    context: ProfileTerminalTabsContext,
    terminal_sessions: TerminalSessionsContext,
    navigate_to_picker: Callback<()>,
    navigate_to_terminal: Callback<HostSession>,
) {
    let active = terminal_sessions.active_terminal.get_untracked();
    if active_terminal_exists(terminal_sessions, active.as_ref()) {
        return;
    }

    let replacement = active.as_ref().and_then(|active| {
        replacement_after_update(
            previous.filter(|previous| previous.profile_id() == tabs.profile_id()),
            tabs,
            &context.project_selections.get_untracked(),
            active,
        )
    });
    terminal_sessions.missing_session_dialog.dismiss();
    if let Some(replacement) = replacement {
        terminal_sessions
            .active_terminal
            .set(Some(replacement.clone()));
        navigate_to_terminal.run(replacement);
    } else {
        terminal_sessions.active_terminal.set(None);
        navigate_to_picker.run(());
    }
}

fn replacement_after_update(
    previous: Option<&ProfileTerminalTabs>,
    tabs: &ProfileTerminalTabs,
    selections: &HashMap<(Option<ProfileId>, ProjectId), HostSession>,
    active: &HostSession,
) -> Option<HostSession> {
    let previous = previous?;
    let previous_tab_index = previous
        .tabs()
        .iter()
        .position(|tab| tab.session() == active)?;
    let previous_project_id = previous.project_id_for_session(active)?;
    let select_project = |project_id: &ProjectId| {
        selections
            .get(&(Some(tabs.profile_id()), project_id.clone()))
            .filter(|selected| {
                tabs.tabs_for_project(project_id)
                    .any(|tab| tab.session() == *selected)
            })
            .cloned()
            .or_else(|| {
                tabs.tabs_for_project(project_id)
                    .next()
                    .map(|tab| tab.session().clone())
            })
    };
    select_project(previous_project_id).or_else(|| {
        tabs.tabs()
            .get(previous_tab_index)
            .or_else(|| tabs.tabs().last())
            .and_then(|tab| select_project(tab.project_id()))
    })
}

pub(crate) async fn persist_open_terminal(
    grpc_client: &MimuxClient,
    context: ProfileTerminalTabsContext,
    session_name: &HostSession,
) -> Result<Option<ProfileId>, RequestError> {
    let Some(profile_id) = context.active_profile_id_untracked() else {
        return Ok(None);
    };
    let session_name = grpc_client.gateway_machine().relative_session(session_name);
    let result = grpc_client
        .profile_terminal_tabs()
        .open_profile_terminal_tab(request(OpenProfileTerminalTabRequest {
            profile_id: *profile_id.as_ref(),
            session_name: session_name.name().to_string(),
            host: session_name.host().map(ToString::to_string),
            insert_after: None,
        }))
        .await;
    match result {
        Ok(_) => Ok(Some(profile_id)),
        Err(error) => {
            let error = RequestError::from(error);
            if error.has_api_reason(ErrorReason::ProfileTerminalSessionNotManaged) {
                Ok(None)
            } else {
                Err(error)
            }
        }
    }
}

pub(crate) async fn persist_closed_terminals(
    grpc_client: &MimuxClient,
    profile_id: Option<ProfileId>,
    session_names: &[HostSession],
) -> Result<(), RequestError> {
    let Some(profile_id) = profile_id else {
        return Ok(());
    };
    let gateway = grpc_client.gateway_machine();
    grpc_client
        .profile_terminal_tabs()
        .close_profile_terminal_tabs(request(CloseProfileTerminalTabsRequest {
            profile_id: *profile_id.as_ref(),
            sessions: session_names
                .iter()
                .map(|session| {
                    mimux_wire::pb::HostSessionName::from(&gateway.relative_session(session))
                })
                .collect(),
        }))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileTerminalTab;

    use super::*;

    fn tab(project_id: &str, session_name: &str) -> ProfileTerminalTab {
        ProfileTerminalTab::new(
            ProjectId::try_new(project_id.to_owned()).unwrap(),
            HostSession::local(
                mimux_models::SessionName::try_new(session_name.to_owned()).unwrap(),
            ),
        )
    }

    fn tabs(values: &[(&str, &str)]) -> ProfileTerminalTabs {
        ProfileTerminalTabs::try_new(
            ProfileId::try_new(1).unwrap(),
            values
                .iter()
                .map(|(project_id, session_name)| tab(project_id, session_name))
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn replacement_prefers_browser_local_selection_then_adjacent_tab() {
        let previous = tabs(&[("MUX", "mux"), ("MUX", "mux-1"), ("LOM", "loom")]);
        let remaining = tabs(&[("MUX", "mux"), ("LOM", "loom")]);
        let selections = HashMap::from([(
            (
                Some(ProfileId::try_new(1).unwrap()),
                ProjectId::try_new("MUX".to_owned()).unwrap(),
            ),
            HostSession::local(mimux_models::SessionName::try_new("mux".to_owned()).unwrap()),
        )]);

        assert_eq!(
            replacement_after_update(
                Some(&previous),
                &remaining,
                &selections,
                &HostSession::local(
                    mimux_models::SessionName::try_new("mux-1".to_owned()).unwrap()
                ),
            ),
            Some(HostSession::local(
                mimux_models::SessionName::try_new("mux".to_owned()).unwrap()
            ))
        );

        let without_project = tabs(&[("LOM", "loom")]);
        assert_eq!(
            replacement_after_update(
                Some(&previous),
                &without_project,
                &selections,
                &HostSession::local(
                    mimux_models::SessionName::try_new("mux-1".to_owned()).unwrap()
                ),
            ),
            Some(HostSession::local(
                mimux_models::SessionName::try_new("loom".to_owned()).unwrap()
            ))
        );
    }

    #[test]
    fn open_outside_profile_context_keeps_its_browser_selection() {
        let profile_id = Some(ProfileId::try_new(1).unwrap());
        let project_id = ProjectId::try_new("BIR".to_owned()).unwrap();
        let selected = HostSession::local(
            mimux_models::SessionName::try_new("birdsong-1".to_owned()).unwrap(),
        );
        let mut selections = HashMap::from([((profile_id, project_id.clone()), selected.clone())]);

        prune_closed_selections(&mut selections, profile_id, std::slice::from_ref(&selected));

        assert_eq!(
            selections_for_profile(profile_id, &selections).get(&project_id),
            Some(&selected)
        );
        prune_closed_selections(&mut selections, profile_id, &[]);
        assert!(selections_for_profile(profile_id, &selections).is_empty());

        selections.insert((None, project_id.clone()), selected.clone());
        prune_closed_selections(&mut selections, None, std::slice::from_ref(&selected));
        assert_eq!(
            selections_for_profile(None, &selections).get(&project_id),
            Some(&selected)
        );
        assert!(selections_for_profile(profile_id, &selections).is_empty());
    }

    #[test]
    fn closed_tabs_clear_only_their_profiles_browser_local_selection() {
        let profile_id = Some(ProfileId::try_new(1).unwrap());
        let project_id = ProjectId::try_new("MUX".to_owned()).unwrap();
        let other_profile_id = Some(ProfileId::try_new(2).unwrap());
        let mut selections = HashMap::from([
            (
                (profile_id, project_id.clone()),
                HostSession::local(mimux_models::SessionName::try_new("mux-1".to_owned()).unwrap()),
            ),
            (
                (other_profile_id, project_id),
                HostSession::local(mimux_models::SessionName::try_new("mux-1".to_owned()).unwrap()),
            ),
        ]);

        prune_closed_selections(
            &mut selections,
            profile_id,
            &tabs(&[("MUX", "mux")])
                .sessions()
                .cloned()
                .collect::<Vec<_>>(),
        );

        assert!(
            !selections.contains_key(&(profile_id, ProjectId::try_new("MUX".to_owned()).unwrap()))
        );
        assert!(selections.contains_key(&(
            other_profile_id,
            ProjectId::try_new("MUX".to_owned()).unwrap()
        )));
    }
}
