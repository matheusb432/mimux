use std::{fmt, str::FromStr};

use leptos::prelude::*;
use leptos_router::{NavigateOptions, hooks::use_location};
use mimux_models::{HostSession, ProfileId};

use super::{
    application_router::AppRoute,
    workspace_route::{SECTION_QUERY, TERMINAL_QUERY},
};
use crate::{
    shared::{
        browser_storage::{BrowserStorageKey, local_storage},
        unsaved_changes::use_guarded_navigate,
    },
    views::{
        profiles::api::query::use_get_active_profile,
        projects::workspace_navigation::ProjectSection,
        settings::workspace_resume_preference::WorkspaceResumePreference,
    },
};

const WORKSPACE_RESUME_STORAGE_KEY: BrowserStorageKey<SavedWorkspaceLocation> =
    BrowserStorageKey::new("mimux.workspace.v1");

struct SavedWorkspaceLocation {
    profile_id: ProfileId,
    url: String,
}

impl SavedWorkspaceLocation {
    fn new(profile_id: ProfileId, url: String) -> Option<Self> {
        valid_workspace_url(&url).then_some(Self { profile_id, url })
    }
}

impl FromStr for SavedWorkspaceLocation {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (profile_id, url) = value.split_once('\n').ok_or(())?;
        let profile_id = profile_id.parse::<i64>().map_err(|_| ())?;
        let profile_id = ProfileId::try_new(profile_id).map_err(|_| ())?;
        Self::new(profile_id, url.to_owned()).ok_or(())
    }
}

impl fmt::Display for SavedWorkspaceLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}\n{}", self.profile_id, self.url)
    }
}

pub(super) fn provide_workspace_resume() {
    let location = use_location();
    let startup_home = location.pathname.get_untracked() == AppRoute::TerminalPicker.path()
        && location.search.get_untracked().is_empty();
    let initialized = StoredValue::new(false);
    let resume_preference = expect_context::<WorkspaceResumePreference>();
    let profile = use_get_active_profile();
    let navigate = use_guarded_navigate();
    Effect::new(move |_| {
        let Some(Ok(Some(profile))) = profile.get() else {
            return;
        };
        let Some(storage) = local_storage() else {
            return;
        };
        let path = location.pathname.get();
        let search = location.search.get();
        if !initialized.get_value() {
            initialized.set_value(true);
            if startup_home
                && resume_preference
                    .resume_last_session_on_startup
                    .get_untracked()
                && let Ok(Some(saved)) = WORKSPACE_RESUME_STORAGE_KEY.read(&storage)
                && saved.profile_id == profile.id()
                && saved.url != AppRoute::TerminalPicker.path()
            {
                navigate(
                    &saved.url,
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
        if let Some(saved) = SavedWorkspaceLocation::new(profile.id(), url) {
            let _ = WORKSPACE_RESUME_STORAGE_KEY.write(&storage, &saved);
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
    let mut query = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect::<std::collections::HashMap<_, _>>();
    query
        .remove(TERMINAL_QUERY)
        .is_some_and(|name| HostSession::from_key(&name).is_some())
        && query
            .get(SECTION_QUERY)
            .is_none_or(|section| ProjectSection::parse(section).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_workspace_location_requires_a_profile_and_valid_route() {
        let stored = "2\n/workspaces/projects/mux/1/files";
        let decoded = stored.parse::<SavedWorkspaceLocation>().unwrap();
        assert_eq!(decoded.profile_id, ProfileId::try_new(2).unwrap());
        assert_eq!(decoded.to_string(), stored);
        let app = "2\n/workspaces/projects/mux/1/apps/heron?link=rounds%2Fdawn%2F2%2F";
        assert_eq!(
            app.parse::<SavedWorkspaceLocation>().unwrap().to_string(),
            app
        );
        for invalid in [
            "0\n/workspaces/projects/mux/1/files",
            "2\n/workspaces/projects/mux/0/files",
            "2\n/settings/system",
            "not-a-profile\n/",
        ] {
            assert!(invalid.parse::<SavedWorkspaceLocation>().is_err());
        }
    }
}
