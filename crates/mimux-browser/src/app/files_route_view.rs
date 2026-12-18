use leptos::prelude::*;
use leptos_router::hooks::{use_location, use_url};
use mimux_models::{ProjectId, host_path};

use super::application_router::{AppRoute, NotFoundView};
use crate::{
    shared::{unsaved_changes::use_switching_navigate, view_transition::SwitchAnimation},
    views::files::{
        files_route::{FilesDirectory, FilesRoute, FilesRouteContext},
        files_view::FilesView,
    },
};

#[component]
pub(super) fn FilesRouteView() -> impl IntoView {
    let app_navigation = super::application_navigation::use_app_navigation();
    let url = use_url();
    let route = Memo::new(move |_| {
        url.with(|url| {
            if url.path().trim_end_matches('/') == AppRoute::Files.path() {
                return Some(FilesRoute::Root);
            }
            let path = url.path().strip_prefix("/files/directory/")?;
            let path = leptos_router::location::Url::unescape(path);
            let query = url::form_urlencoded::parse(url.search().as_bytes())
                .into_owned()
                .collect::<std::collections::HashMap<_, _>>();
            let project = match (query.get("project"), query.get("root")) {
                (None, None) => None,
                (Some(id), Some(root)) => {
                    Some((ProjectId::try_new(id.clone()).ok()?, root.clone()))
                }
                _ => return None,
            };
            // Preserve Windows drive roots when normalizing URL paths.
            let path = if host_path::is_absolute(&path) {
                path
            } else {
                format!("/{path}")
            };
            let directory = match query.get("uploads").map(String::as_str) {
                None => FilesDirectory::try_new(path, project),
                Some("1") => FilesDirectory::try_uploads(path, project?),
                Some(_) => return None,
            };
            directory.ok().map(FilesRoute::Directory)
        })
    });
    let navigate = use_switching_navigate();
    let navigation = Callback::new(move |route: FilesRoute| {
        navigate(
            &files_url(&route),
            leptos_router::NavigateOptions::default(),
            Some(SwitchAnimation::Crossfade),
        );
    });
    view! {
        <Show when=move || route.get().is_some() fallback=NotFoundView>
            <FilesView
                on_back=Callback::new(move |()| app_navigation.terminal.picker())
                navigation=FilesRouteContext {
                    current: route.into(),
                    navigate: navigation,
                }
            />
        </Show>
    }
}

pub(super) fn files_url(route: &FilesRoute) -> String {
    let FilesRoute::Directory(directory) = route else {
        return AppRoute::Files.path().to_owned();
    };
    let mut path = directory
        .path()
        .trim_start_matches('/')
        .split('/')
        .map(leptos_router::location::Url::escape)
        .collect::<Vec<_>>()
        .join("/");
    if directory.path().starts_with("//") {
        path.insert_str(0, "%2F%2F");
    }
    let mut url = format!("{}/directory/{path}", AppRoute::Files.path());
    if let Some((id, root)) = directory.project() {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("project", id.as_ref())
            .append_pair("root", root)
            .finish();
        url.push('?');
        url.push_str(&query);
        if directory.is_uploads() {
            url.push_str("&uploads=1");
        }
    }
    url
}

#[derive(Clone, Copy)]
pub(super) struct FilesRouteHistory(pub(super) RwSignal<String>);

pub(super) fn provide_files_route_history() {
    let history = FilesRouteHistory(RwSignal::new(AppRoute::Files.path().to_owned()));
    let location = use_location();
    Effect::new(move |_| {
        let path = location.pathname.get();
        let query = location.search.get();
        if is_files_path(&path) {
            history.0.set(if query.is_empty() {
                path
            } else {
                format!("{path}?{query}")
            });
        }
    });
    provide_context(history);
}

pub(super) fn is_files_path(path: &str) -> bool {
    path == AppRoute::Files.path() || path.starts_with("/files/")
}
