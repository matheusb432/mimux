use mimux_models::apps::{LocalApp, LocalApps};

use super::{LocalAppState, app_starts::AppStarts};
use crate::ports::LocalAppSockets;

#[derive(Debug)]
pub struct ListApps;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppListing {
    pub app: LocalApp,
    pub state: LocalAppState,
}

/// The configured apps in configuration order, each with whether its socket answers now. It
/// starts nothing.
#[cqrsy::query]
pub async fn execute(
    _: ListApps,
    apps: &LocalApps,
    starts: &AppStarts,
    sockets: &impl LocalAppSockets,
) -> Vec<AppListing> {
    let mut listings = Vec::with_capacity(apps.len());
    for app in apps {
        let probe = sockets.probe(&app.socket).await;
        listings.push(AppListing {
            app: app.clone(),
            state: LocalAppState::new(&probe, starts.phase(&app.id)),
        });
    }
    listings
}
