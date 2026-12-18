//! Immediate edits to the active profile from Home.

use std::time::Duration;

use leptos::{leptos_dom::helpers::set_timeout_with_handle, prelude::*};
use leptos_fetch::QueryClient;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{
    Locale, add_profile_projects_error_message, delete_profile_project_error_message,
    update_profile_error_message, use_i18n,
};
use mimux_models::{
    Profile, ProfileId, ProfileProject, ProjectId,
    connections::ConnectionOrigin,
    profiles::update::{ObservedChange, ProfileUpdate},
};
use mimux_wire::pb::ErrorReason;

use crate::{
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::lucide_icon::LucideIcon,
    },
    views::{
        connections::gateway::Gateway,
        profiles::api::query::{
            ActiveProfileMemo, reconcile_profile_queries_after_mutation, use_get_active_profile,
        },
    },
};

#[derive(Clone)]
struct Removal {
    origin: ConnectionOrigin,
    profile: ProfileId,
    project: ProjectId,
    name: String,
    undo: ObservedChange<Vec<ProjectId>>,
}

fn undo_order(
    members: &[ProfileProject],
    removed: &ProjectId,
) -> Option<ObservedChange<Vec<ProjectId>>> {
    let replacement: Vec<_> = members.iter().map(|member| member.id().clone()).collect();
    let mut observed = replacement.clone();
    observed.remove(observed.iter().position(|id| id == removed)?);
    Some(ObservedChange {
        observed,
        replacement,
    })
}

#[derive(Clone)]
enum Edit {
    Remove(Removal),
    Undo(Removal),
    Add(ProfileId, ProjectId, Callback<ProjectId>),
}

impl Removal {
    async fn restore(&self, client: &MimuxClient, gateway: Gateway) -> Result<(), RequestError> {
        let update = ProfileUpdate::replace_projects(self.profile, self.undo.clone());
        match client.update_profile(&update).await {
            // Preserve concurrent edits. Profile numbers are local to the serving box.
            Err(error)
                if error.reason() == Some(ErrorReason::ProjectOrderConflict)
                    && gateway.origin_untracked() == self.origin =>
            {
                client
                    .add_profile_project(self.profile, &self.project)
                    .await?;
                Ok(())
            }
            result => result.map_err(Into::into),
        }
    }
}

impl Edit {
    async fn save(&self, client: &MimuxClient, gateway: Gateway) -> Result<(), RequestError> {
        match self {
            Self::Add(profile, project, _) => client.add_profile_project(*profile, project).await,
            Self::Remove(row) => {
                client
                    .delete_profile_project(row.profile, &row.project)
                    .await
            }
            Self::Undo(row) => return row.restore(client, gateway).await,
        }
        .map_err(Into::into)
    }

    fn finish(
        self,
        result: Result<(), RequestError>,
        active: ActiveProfileMemo,
        removals: RwSignal<Vec<Removal>>,
        toasts: ToastContext,
        locale: Locale,
    ) {
        if removals.is_disposed() {
            return;
        }
        if let Err(error) = result {
            toasts.error(report_request_error(
                "editing Home profile projects",
                locale,
                &error,
                match self {
                    Self::Remove(_) => delete_profile_project_error_message,
                    Self::Add(..) => add_profile_projects_error_message,
                    Self::Undo(_) => update_profile_error_message,
                },
            ));
            return;
        }
        match self {
            Self::Remove(row) => removals.update(|rows| {
                rows.retain(|other| other.profile != row.profile || other.project != row.project);
                if rows.len() == 4 {
                    rows.remove(0);
                }
                rows.push(row);
            }),
            Self::Add(profile, project, added) => {
                dismiss_removal(removals, profile, &project);
                if active
                    .get_untracked()
                    .and_then(Result::ok)
                    .flatten()
                    .is_some_and(|current| current.id() == profile)
                {
                    added.try_run(project);
                }
            }
            Self::Undo(_) => {}
        }
    }
}

fn dismiss_removal(removals: RwSignal<Vec<Removal>>, profile: ProfileId, project: &ProjectId) {
    removals
        .try_update(|rows| rows.retain(|row| row.profile != profile || &row.project != project));
}

#[derive(Clone, Copy)]
pub(super) struct HomeMembership {
    active: ActiveProfileMemo,
    gateway: Gateway,
    edit: Action<Edit, ()>,
    pending: Memo<bool>,
    removals: RwSignal<Vec<Removal>>,
}

impl HomeMembership {
    pub(super) fn provide() {
        let client = expect_context::<MimuxClient>();
        let queries = expect_context::<QueryClient>();
        let gateway = expect_context::<Gateway>();
        let toasts = expect_context::<ToastContext>();
        let i18n = use_i18n();
        let active = use_get_active_profile();
        let removals = RwSignal::new(Vec::<Removal>::new());
        let edit = Action::new_local(move |edit: &Edit| {
            let edit = edit.clone();
            let client = client.clone();
            async move {
                let result = edit.save(&client, gateway).await;
                reconcile_profile_queries_after_mutation(queries, &result).await;
                edit.finish(
                    result,
                    active,
                    removals,
                    toasts,
                    i18n.get_locale_untracked(),
                );
            }
        });
        provide_context(Self {
            active,
            gateway,
            edit,
            pending: edit.pending(),
            removals,
        });
    }

    pub(super) fn profile(self) -> Option<Profile> {
        self.active.get()?.ok()?
    }

    pub(super) fn pending(self) -> bool {
        self.pending.get()
    }

    pub(super) fn add(self, project: ProjectId, added: Callback<ProjectId>) {
        if !self.pending.get_untracked()
            && let Some(profile) = untrack(|| self.profile())
        {
            self.edit
                .dispatch_local(Edit::Add(profile.id(), project, added));
        }
    }

    pub(super) fn remove(self, project: &ProjectId, name: String) {
        if !self.pending.get_untracked()
            && let Some(profile) = untrack(|| self.profile())
            && let Some(undo) = undo_order(profile.projects(), project)
        {
            self.edit.dispatch_local(Edit::Remove(Removal {
                origin: self.gateway.origin_untracked(),
                profile: profile.id(),
                project: project.clone(),
                name,
                undo,
            }));
        }
    }

    pub(super) fn members(self) -> Memo<Option<Vec<ProfileProject>>> {
        let input = self.edit.input();
        Memo::new(move |_| {
            let profile = self.active.get()?.ok()?;
            let mut members = profile
                .as_ref()
                .map_or_default(|profile| profile.projects().to_vec());
            if let Some(Edit::Remove(row)) = input.get()
                && profile
                    .as_ref()
                    .is_some_and(|profile| profile.id() == row.profile)
                && self.gateway.origin() == row.origin
            {
                members.retain(|member| member.id() != &row.project);
            }
            Some(members)
        })
    }
}

#[component]
pub(super) fn RemovalToasts() -> impl IntoView {
    let membership = expect_context::<HomeMembership>();
    let rows = membership.removals;
    let i18n = use_i18n();
    view! {
        <div class="home-removals" role="status">
            <div class="home-removals-stack">
                <For
                    each=move || {
                        let origin = membership.gateway.origin();
                        rows.get()
                            .into_iter()
                            .filter(|row| row.origin == origin)
                            .collect::<Vec<_>>()
                    }
                    key=|row| (row.profile, row.project.clone())
                    let:row
                >
                    {
                        let project = row.project.clone();
                        let profile = row.profile;
                        let dismiss = move || dismiss_removal(rows, profile, &project);
                        if let Ok(timer) = set_timeout_with_handle(
                            dismiss.clone(),
                            Duration::from_secs(8),
                        ) {
                            on_cleanup(move || timer.clear());
                        }
                        let message = t_string!(
                            i18n, profile_projects.removed, project = row.name.clone()
                        );
                        view! {
                            <div class="ui-toast ui-toast-success home-removal">
                                <span>{message}</span>
                                <button
                                    type="button"
                                    disabled=move || membership.pending()
                                    on:click=move |_| {
                                        if !membership.pending.get_untracked()
                                            && row.origin == membership.gateway.origin_untracked()
                                        {
                                            membership.edit.dispatch_local(Edit::Undo(row.clone()));
                                            dismiss();
                                        }
                                    }
                                >
                                    <LucideIcon icon=icondata::LuUndo2 size=16 />
                                    {t_string!(i18n, profile_projects.undo)}
                                </button>
                            </div>
                        }
                    }
                </For>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_checks_the_order_left_by_removal_before_restoring_the_original_order() {
        let ids = ["RV", "SKY", "CLD"].map(|name| ProjectId::try_new(name.to_owned()).unwrap());
        let members = ids.clone().map(ProfileProject::new);
        let change = undo_order(&members, &ids[1]).unwrap();
        assert_eq!(change.observed, [ids[0].clone(), ids[2].clone()]);
        assert_eq!(change.replacement, ids);
        assert!(undo_order(&members[1..], &ids[0]).is_none());
    }
}
