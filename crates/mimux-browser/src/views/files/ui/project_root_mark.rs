//! Project appearance mark used by Files navigation surfaces.

use leptos::prelude::*;
use mimux_models::ProjectMuxSessionName;

use crate::{
    entities::{
        profiles::{api::query::use_get_profiles, project_appearance::ProjectAppearanceMark},
        projects::{api::query::use_list_projects, enabled_projects},
    },
    shared::ui::{icon_tile::IconTile, lucide_icon::LucideIcon},
};

#[component]
pub(in crate::views::files) fn ProjectRootMark(
    project: Option<ProjectMuxSessionName>,
) -> impl IntoView {
    let profiles_query = use_get_profiles();
    let projects_query = use_list_projects();

    view! {
        {move || {
            profiles_query
                .get()
                .and_then(Result::ok)
                .and_then(|profiles| {
                    let profile = profiles.active_profile()?;
                    let project_mux_session_name = project.as_ref()?;
                    let projects = enabled_projects(projects_query.get().and_then(Result::ok)?);
                    let project_id = projects
                        .iter()
                        .find(|project| { project.mux_session_name() == project_mux_session_name })?
                        .id();
                    profile
                        .projects()
                        .iter()
                        .find(|profile_project| profile_project.id() == project_id)
                        .map(|profile_project| profile_project.appearance().clone())
                })
                .map_or_else(
                    || {
                        view! {
                            <IconTile>
                                <LucideIcon icon=icondata::LuFolderGit2 size=20 />
                            </IconTile>
                        }
                            .into_any()
                    },
                    |appearance| {
                        view! { <ProjectAppearanceMark appearance=appearance size=20 /> }.into_any()
                    },
                )
        }}
    }
}
