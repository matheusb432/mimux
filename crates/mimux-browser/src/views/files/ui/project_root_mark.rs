//! Project appearance mark used by Files navigation surfaces.

use leptos::prelude::*;
use mimux_models::ProjectId;

use crate::{
    entities::{
        profiles::project_appearance::ProjectAppearanceMark,
        projects::{api::query::use_list_projects, enabled_projects},
    },
    shared::ui::{icon_tile::IconTile, lucide_icon::LucideIcon},
};

#[component]
pub(in crate::views::files) fn ProjectRootMark(project_id: ProjectId) -> impl IntoView {
    let projects_query = use_list_projects();

    view! {
        {move || {
            projects_query
                .get()
                .and_then(Result::ok)
                .map(enabled_projects)
                .and_then(|projects| {
                    projects
                        .into_iter()
                        .find(|project| project.id() == &project_id)
                        .map(|project| project.appearance().clone())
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
