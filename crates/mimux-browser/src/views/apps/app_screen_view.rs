//! An app on its own screen, without a project: from Home's app button and items no project
//! holds.

use leptos::prelude::*;
use leptos_i18n::t_string;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_params_map, use_query_map},
};
use mimux_i18n::use_i18n;
use mimux_models::apps::{AppId, AppLink};

use super::{
    api::list_apps::use_listed_apps,
    app_frame::AppFrame,
    app_frames::{AppFrameKey, AppFrames},
    app_mark::AppMark,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        ui::{app_bar::AppBar, screen::Screen, status_state::StatusState},
        unsaved_changes::use_guarded_navigate,
    },
};

pub(crate) const APPS_SEGMENT: &str = "apps";
pub(crate) const APP_PARAMETER: &str = "app";
/// Where the screen's frame, or an app section's, opens.
pub(crate) const LINK_QUERY: &str = "link";

/// The standalone screen's URL for `app` at `link`.
pub(crate) fn app_screen_url(app: &AppId, link: &AppLink) -> String {
    let path = format!("/{APPS_SEGMENT}/{app}");
    if link.as_ref().is_empty() {
        return path;
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(LINK_QUERY, link.as_ref())
        .finish();
    format!("{path}?{query}")
}

/// The app whose standalone screen `path` names.
pub(crate) fn screen_app(path: &str) -> Option<AppId> {
    let id = path
        .strip_prefix('/')?
        .strip_prefix(APPS_SEGMENT)?
        .strip_prefix('/')?;
    AppId::try_new(id.trim_end_matches('/').to_owned()).ok()
}

/// Parses the screen's link query, opening the app's root when it is missing or unusable.
fn screen_link(query: Option<String>) -> AppLink {
    query
        .and_then(|link| AppLink::try_new(link).ok())
        .unwrap_or_default()
}

#[component]
pub(crate) fn AppScreenView() -> impl IntoView {
    let i18n = use_i18n();
    let params = use_params_map();
    let query = use_query_map();
    let app = Memo::new(move |_| {
        params
            .with(|params| params.get(APP_PARAMETER))
            .and_then(|app| AppId::try_new(app).ok())
    });
    let link = Memo::new(move |_| screen_link(query.with(|query| query.get(LINK_QUERY))));
    let apps = use_listed_apps();
    let listed = Memo::new(move |_| {
        let app = app.get()?;
        apps.with(|apps| apps.iter().find(|listed| listed.id == app).cloned())
    });
    let title = Signal::derive(move || {
        listed
            .with(|listed| listed.as_ref().map(|listed| listed.name.to_string()))
            .or_else(|| app.get().map(|app| app.to_string()))
            .unwrap_or_default()
    });
    let icon = Signal::derive(move || listed.with(|listed| listed.as_ref()?.icon.clone()));
    let navigation = use_app_navigation();
    let location = use_location();
    let back = Callback::new(move |()| {
        // An opener that pushed this screen left its own URL as the entry's state.
        if location
            .state
            .with_untracked(|state| state.to_js_value().is_string())
        {
            let _ = window().history().and_then(|history| history.back());
        } else {
            navigation.terminal.picker();
        }
    });
    view! {
        <Screen>
            <AppBar
                title
                title_icon=ViewFn::from(move || view! { <AppMark icon size=20 /> })
                on_back=back
            />
            {move || match app.get() {
                Some(app) => view! { <AppScreenFrame app link /> }.into_any(),
                None => {
                    view! { <StatusState message=t_string!(i18n, application.view_not_found) /> }
                        .into_any()
                }
            }}
        </Screen>
    }
}

/// The screen's frame, mounted while the screen shows and counted among the page's frames.
#[component]
fn AppScreenFrame(app: AppId, link: Memo<AppLink>) -> impl IntoView {
    let frames = AppFrames::expect();
    let key = AppFrameKey::Screen(app.clone());
    frames.show(&key);
    let mounted_key = key.clone();
    let mounted = Memo::new(move |_| frames.is_mounted(&mounted_key));
    let cleanup_key = key.clone();
    on_cleanup(move || frames.unmount(&cleanup_key));
    let navigate = use_guarded_navigate();
    let location = use_location();
    let location_app = app.clone();
    let on_location = Callback::new(move |reported: AppLink| {
        navigate(
            &app_screen_url(&location_app, &reported),
            NavigateOptions {
                replace: true,
                scroll: false,
                // Keeps the opener's marker, so back still returns to it.
                state: location.state.get_untracked(),
                ..NavigateOptions::default()
            },
        );
    });
    view! {
        <Show when=move || mounted.get()>
            <AppFrame
                app=app.clone()
                project=None
                key=key.clone()
                shown=true
                link=Signal::derive(move || Some(link.get()))
                on_location
            />
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_screens_path_names_its_app() {
        let heron = AppId::try_new("heron".to_owned()).unwrap();
        assert_eq!(screen_app("/apps/heron"), Some(heron.clone()));
        assert_eq!(screen_app("/apps/heron/"), Some(heron));
        for path in [
            "/apps",
            "/apps/",
            "/apps/Her on",
            "/appsx/heron",
            "/terminal",
        ] {
            assert_eq!(screen_app(path), None, "{path}");
        }
    }

    #[test]
    fn the_screen_url_carries_its_link_and_reads_it_back() {
        let app = AppId::try_new("heron".to_owned()).unwrap();
        let link = AppLink::try_new("rounds/dawn chorus/2/?view=grid".to_owned());
        assert!(link.is_err(), "links are already percent-encoded");
        let link = AppLink::try_new("rounds/dawn%20chorus/2/?view=grid".to_owned()).unwrap();
        let url = app_screen_url(&app, &link);
        assert_eq!(
            url,
            "/apps/heron?link=rounds%2Fdawn%2520chorus%2F2%2F%3Fview%3Dgrid"
        );
        let query = url.split_once('?').unwrap().1;
        let decoded = url::form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == LINK_QUERY)
            .map(|(_, value)| value.into_owned());
        assert_eq!(screen_link(decoded), link);
        assert_eq!(app_screen_url(&app, &AppLink::default()), "/apps/heron");
        assert_eq!(screen_link(Some("../files".to_owned())), AppLink::default());
        assert_eq!(screen_link(None), AppLink::default());
    }
}
