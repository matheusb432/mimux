use std::{fmt, str::FromStr};

use leptos::prelude::*;
use leptos_router::{NavigateOptions, hooks::use_location};
use mimux_models::{HostSession, Profile, ProfileId, workspace::ProfileSharedId};

use super::{
    application_router::AppRoute,
    workspace_route::{SECTION_QUERY, TERMINAL_QUERY},
};
use crate::{
    shared::{browser_storage::BrowserStorageKey, unsaved_changes::use_guarded_navigate},
    views::{
        apps::app_screen_view,
        connections::device_lock::passcode_marker::workspace_storage,
        profiles::api::query::use_get_active_profile,
        projects::workspace_navigation::ProjectSection,
        settings::workspace_resume_preference::WorkspaceResumePreference,
        terminal::host_away_landing::{HostAwayRedirect, HostAwayRedirects},
    },
};

const WORKSPACE_RESUME_STORAGE_KEY: BrowserStorageKey<SavedWorkspaceLocation> =
    BrowserStorageKey::new("mimux.workspace.v1");

/// The profile a saved location belongs to: by the identity every box of the workspace gives it,
/// or, as the app saved it before, by the number one box gave it.
#[derive(Clone, Debug, Eq, PartialEq)]
enum SavedProfile {
    Shared(ProfileSharedId),
    Numbered(ProfileId),
}

impl SavedProfile {
    fn new(profile: &Profile) -> Self {
        profile.shared_id().map_or_else(
            || Self::Numbered(profile.id()),
            |shared| Self::Shared(shared.clone()),
        )
    }

    fn matches(&self, profile: &Profile) -> bool {
        match self {
            Self::Shared(shared) => profile.shared_id() == Some(shared),
            Self::Numbered(id) => profile.id() == *id,
        }
    }
}

impl FromStr for SavedProfile {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if let Ok(number) = value.parse::<i64>() {
            return ProfileId::try_new(number)
                .map(Self::Numbered)
                .map_err(|_| ());
        }
        ProfileSharedId::try_new(value.to_owned())
            .map(Self::Shared)
            .map_err(|_| ())
    }
}

impl fmt::Display for SavedProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shared(shared) => shared.fmt(formatter),
            Self::Numbered(id) => id.fmt(formatter),
        }
    }
}

struct SavedWorkspaceLocation {
    profile: SavedProfile,
    url: String,
}

impl SavedWorkspaceLocation {
    fn new(profile: SavedProfile, url: String) -> Option<Self> {
        valid_workspace_url(&url).then_some(Self { profile, url })
    }
}

impl FromStr for SavedWorkspaceLocation {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (profile, url) = value.split_once('\n').ok_or(())?;
        Self::new(profile.parse()?, url.to_owned()).ok_or(())
    }
}

impl fmt::Display for SavedWorkspaceLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}\n{}", self.profile, self.url)
    }
}

/// How the saved location follows the workspace while it moves off a session on an away host on
/// its own, so the next launch returns to that session once its host answers.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum ResumeHold {
    #[default]
    Free,
    /// The workspace is moving from `from_url` toward `to`.
    Redirecting {
        to: HostAwayRedirect,
        from_url: String,
    },
    /// The workspace shows `url`, where a redirect took it.
    Redirected { url: String },
}

/// Where the workspace shows: `url`, and the session it names.
#[derive(Clone, Copy, Debug)]
struct ShownWorkspaceLocation<'a> {
    url: &'a str,
    target: Option<&'a HostSession>,
}

impl ShownWorkspaceLocation<'_> {
    fn shows(&self, redirect: &HostAwayRedirect) -> bool {
        match redirect {
            HostAwayRedirect::Session(session) => self.target == Some(session),
            HostAwayRedirect::Home => self.url == AppRoute::TerminalPicker.path(),
        }
    }
}

impl ResumeHold {
    /// The hold once the workspace shows `shown`, and whether the saved location takes it: every
    /// location saves except where a redirect took the workspace, until it leaves there.
    fn follow(self, shown: ShownWorkspaceLocation<'_>) -> (Self, bool) {
        match self {
            Self::Redirecting { to, .. } if shown.shows(&to) => (
                Self::Redirected {
                    url: shown.url.to_owned(),
                },
                false,
            ),
            Self::Redirecting { to, from_url } if from_url == shown.url => {
                (Self::Redirecting { to, from_url }, true)
            }
            Self::Redirected { url } if url == shown.url => (Self::Redirected { url }, false),
            Self::Free | Self::Redirecting { .. } | Self::Redirected { .. } => (Self::Free, true),
        }
    }
}

pub(super) fn provide_workspace_resume(target: Memo<Option<HostSession>>) {
    let location = use_location();
    let startup_home = location.pathname.get_untracked() == AppRoute::TerminalPicker.path()
        && location.search.get_untracked().is_empty();
    let initialized = StoredValue::new(false);
    let resume_preference = expect_context::<WorkspaceResumePreference>();
    let profile = use_get_active_profile();
    let navigate = use_guarded_navigate();
    let redirects = expect_context::<HostAwayRedirects>();
    let hold = StoredValue::new(ResumeHold::Free);
    let shown_url = StoredValue::new(None::<String>);
    Effect::new(move |_| {
        let Some(Ok(Some(profile))) = profile.get() else {
            return;
        };
        let Some(storage) = workspace_storage() else {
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
                && saved.profile.matches(&profile)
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
        let target = target.get();
        if let Some(to) = redirects.take() {
            hold.set_value(ResumeHold::Redirecting {
                to,
                from_url: shown_url.get_value().unwrap_or_default(),
            });
        }
        shown_url.set_value(Some(url.clone()));
        let (next_hold, saves) = hold.get_value().follow(ShownWorkspaceLocation {
            url: &url,
            target: target.as_ref(),
        });
        hold.set_value(next_hold);
        if !saves {
            return;
        }
        if let Some(saved) = SavedWorkspaceLocation::new(SavedProfile::new(&profile), url) {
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
    if app_screen_view::screen_app(path).is_some() {
        return url::form_urlencoded::parse(query.as_bytes())
            .all(|(key, _)| key == app_screen_view::LINK_QUERY);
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

    fn session(value: &str) -> HostSession {
        HostSession::remote(
            mimux_models::RemoteHost::try_new("tower".to_owned()).unwrap(),
            mimux_models::SessionName::try_new(value.to_owned()).unwrap(),
        )
    }

    /// Follows the workspace through `shown` from `hold`, listing the urls the saved location
    /// takes.
    fn saved_urls(mut hold: ResumeHold, shown: &[(&str, Option<HostSession>)]) -> Vec<String> {
        let mut saved_urls = Vec::new();
        for (url, target) in shown {
            let takes_url;
            (hold, takes_url) = hold.follow(ShownWorkspaceLocation {
                url,
                target: target.as_ref(),
            });
            if takes_url {
                saved_urls.push((*url).to_owned());
            }
        }
        saved_urls
    }

    #[test]
    fn a_redirect_off_an_away_session_keeps_the_saved_location_until_the_user_moves_on() {
        let away = "/workspaces/projects/mux/tower:1/terminal";
        let answering = "/workspaces/projects/cove/1/terminal";
        let elsewhere = "/workspaces/projects/cove/1/files";
        let redirecting = |to| ResumeHold::Redirecting {
            to,
            from_url: away.to_owned(),
        };
        assert_eq!(
            saved_urls(
                redirecting(HostAwayRedirect::Session(session("cove"))),
                &[
                    (away, Some(session("mux"))),
                    (answering, Some(session("cove"))),
                    (answering, Some(session("cove"))),
                    (elsewhere, Some(session("cove"))),
                ],
            ),
            [away, elsewhere],
            "the session it moved to saves once the user moves from it"
        );
        assert_eq!(
            saved_urls(
                redirecting(HostAwayRedirect::Home),
                &[("/", None), (answering, Some(session("cove")))],
            ),
            [answering]
        );
        assert_eq!(
            saved_urls(
                redirecting(HostAwayRedirect::Home),
                &[(elsewhere, Some(session("cove"))), ("/", None)],
            ),
            [elsewhere, "/"],
            "a redirect overtaken by the user's own move holds nothing"
        );
        assert_eq!(
            saved_urls(
                ResumeHold::Free,
                &[(away, Some(session("mux"))), ("/", None)]
            ),
            [away, "/"]
        );
    }

    #[test]
    fn a_device_with_a_passcode_forgets_the_saved_location() {
        assert!(
            crate::views::connections::device_lock::passcode_marker::reveals_workspace(
                WORKSPACE_RESUME_STORAGE_KEY.name()
            )
        );
    }

    #[test]
    fn saved_workspace_location_requires_a_profile_and_valid_route() {
        let stored = "2\n/workspaces/projects/mux/1/files";
        let decoded = stored.parse::<SavedWorkspaceLocation>().unwrap();
        assert_eq!(
            decoded.profile,
            SavedProfile::Numbered(ProfileId::try_new(2).unwrap())
        );
        assert_eq!(decoded.to_string(), stored);
        let shared = format!(
            "{}\n/workspaces/projects/mux/tower:1/files",
            "0f".repeat(16)
        );
        assert_eq!(
            shared
                .parse::<SavedWorkspaceLocation>()
                .unwrap()
                .to_string(),
            shared
        );
        for app in [
            "2\n/workspaces/projects/mux/1/apps/heron?link=rounds%2Fdawn%2F2%2F",
            "2\n/apps/heron?link=rounds%2Fdawn%2F2%2F",
            "2\n/apps/heron",
        ] {
            assert_eq!(
                app.parse::<SavedWorkspaceLocation>().unwrap().to_string(),
                app
            );
        }
        for invalid in [
            "0\n/workspaces/projects/mux/1/files",
            "2\n/workspaces/projects/mux/0/files",
            "2\n/settings/system",
            "2\n/apps/Her on",
            "2\n/apps/heron?terminal=mux",
            "not-a-profile\n/",
            "0F0F\n/",
        ] {
            assert!(invalid.parse::<SavedWorkspaceLocation>().is_err());
        }
    }

    #[test]
    fn a_saved_location_finds_its_profile_on_either_box_by_its_shared_id() {
        let shared = ProfileSharedId::try_new("0f".repeat(16)).unwrap();
        let profile = |id: i64| {
            Profile::try_new(
                ProfileId::try_new(id).unwrap(),
                mimux_models::ProfileName::try_new("work".to_owned()).unwrap(),
                Vec::<mimux_models::ProjectId>::new(),
                mimux_models::ProfileFileFilter::ProfileProjects,
                mimux_models::profiles::appearance::ProfileAppearance::try_new(
                    "folder-git-2",
                    "#f47700",
                )
                .unwrap(),
            )
            .unwrap()
            .with_shared_id(Some(shared.clone()))
        };
        let on_tower = SavedProfile::new(&profile(2));
        assert!(
            on_tower.matches(&profile(7)),
            "gus numbers the same profile 7"
        );
        assert!(
            SavedProfile::Numbered(ProfileId::try_new(2).unwrap()).matches(&profile(2)),
            "a location saved before shared ids matches the box that saved it"
        );
    }
}
