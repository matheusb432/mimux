use leptos::prelude::*;
use leptos_router::{NavigateOptions, hooks::use_location};
use mimux_models::SessionName;

use super::{
    application_router::AppRoute,
    workspace_route::{SECTION_QUERY, TERMINAL_QUERY},
};
use crate::{
    shared::unsaved_changes::use_guarded_navigate,
    views::{
        profiles::api::query::use_get_active_profile,
        projects::workspace_navigation::ProjectSection,
    },
};

const STORAGE_KEY: &str = "mimux.workspace.v1";

pub(super) fn provide_workspace_resume() {
    let location = use_location();
    let startup_home = location.pathname.get_untracked() == AppRoute::TerminalPicker.path()
        && location.search.get_untracked().is_empty();
    let initialized = StoredValue::new(false);
    let profile = use_get_active_profile();
    let navigate = use_guarded_navigate();
    Effect::new(move |_| {
        let Some(Ok(Some(profile))) = profile.get() else {
            return;
        };
        let Some(storage) =
            web_sys::window().and_then(|window| window.local_storage().ok().flatten())
        else {
            return;
        };
        let path = location.pathname.get();
        let search = location.search.get();
        if !initialized.get_value() {
            initialized.set_value(true);
            if startup_home
                && let Ok(Some(saved)) = storage.get_item(STORAGE_KEY)
                && let Some((id, url)) = saved.split_once('\n')
                && id == profile.id().to_string()
                && valid_workspace_url(url)
                && url != AppRoute::TerminalPicker.path()
            {
                navigate(
                    url,
                    NavigateOptions {
                        replace: true,
                        ..NavigateOptions::default()
                    },
                );
                return;
            }
        }
        let url = if search.is_empty() {
            path
        } else {
            format!("{path}?{search}")
        };
        if valid_workspace_url(&url) {
            let _ = storage.set_item(STORAGE_KEY, &format!("{}\n{url}", profile.id()));
        }
    });
}

fn valid_workspace_url(value: &str) -> bool {
    if value == AppRoute::TerminalPicker.path() {
        return true;
    }
    let (path, query) = value.split_once('?').unwrap_or((value, ""));
    if super::workspace_route::WorkspaceRoute::parse(path, query).is_some() {
        return true;
    }
    if path != AppRoute::TerminalSession.path() {
        return false;
    }
    let query = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect::<std::collections::HashMap<_, _>>();
    query
        .get(TERMINAL_QUERY)
        .is_some_and(|name| SessionName::try_new(name.clone()).is_ok())
        && query
            .get(SECTION_QUERY)
            .is_none_or(|section| ProjectSection::parse(section).is_some())
}
