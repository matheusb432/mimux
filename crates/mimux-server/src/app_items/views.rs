//! Which apps' tabs clients show now.

use std::{collections::HashMap, sync::Arc};

use mimux_models::apps::AppId;
use tokio::sync::watch;

/// How many clients show each app's tab, holding only the apps some client shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct ViewedApps(HashMap<AppId, usize>);

impl ViewedApps {
    pub(super) fn contains(&self, app: &AppId) -> bool {
        self.0.contains_key(app)
    }

    pub(super) fn apps(&self) -> impl Iterator<Item = &AppId> {
        self.0.keys()
    }

    fn add(&mut self, app: &AppId) {
        *self.0.entry(app.clone()).or_default() += 1;
    }

    fn remove(&mut self, app: &AppId) {
        if let Some(viewers) = self.0.get_mut(app) {
            *viewers -= 1;
            if *viewers == 0 {
                self.0.remove(app);
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct AppViews(Arc<watch::Sender<ViewedApps>>);

impl AppViews {
    pub(super) fn view(&self, app: Option<AppId>) -> AppView {
        if let Some(app) = &app {
            self.0.send_modify(|viewed| viewed.add(app));
        }
        AppView {
            views: self.clone(),
            app,
        }
    }

    pub(super) fn subscribe(&self) -> watch::Receiver<ViewedApps> {
        self.0.subscribe()
    }
}

/// One client showing an app's tab, or none, until dropped.
#[derive(Debug)]
pub(crate) struct AppView {
    views: AppViews,
    app: Option<AppId>,
}

impl Drop for AppView {
    fn drop(&mut self) {
        if let Some(app) = &self.app {
            self.views.0.send_modify(|viewed| viewed.remove(app));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn app(id: &str) -> AppId {
        AppId::try_new(id.to_owned()).unwrap()
    }

    #[test]
    fn an_app_stays_viewed_while_any_client_shows_it() {
        let views = AppViews::default();
        let viewed = views.subscribe();
        let first = views.view(Some(app("heron")));
        let second = views.view(Some(app("heron")));
        let none = views.view(None);
        drop(first);
        assert!(viewed.borrow().contains(&app("heron")));
        drop(second);
        drop(none);
        assert_eq!(*viewed.borrow(), ViewedApps::default());
    }
}
