//! The service worker must never pin `/tab-profiles`.
//!
//! Profiles live on the server and are shared across devices, so a profile
//! created elsewhere has to appear on the next fetch. A cache-first service
//! worker that pins the endpoint is the device-divergence bug the phone hit.

use std::time::Duration;

use anyhow::Result;
use sapp_e2e::{
    app::{self, ServerOptions, TabProfileSeed},
    poll,
};
use serde::Deserialize;

use crate::support::Spec;

/// The `/tab-profiles` payload, narrowed to the names this spec asserts on.
#[derive(Debug, Deserialize)]
struct TabProfilesConfig {
    profiles: Vec<TabProfile>,
}

#[derive(Debug, Deserialize)]
struct TabProfile {
    name: String,
}

/// Reads `/tab-profiles` through the page, so the service worker intercepts it.
async fn profiles_through_page(page: &playwright_rs::protocol::Page) -> Result<Vec<String>> {
    let config: TabProfilesConfig = page
        .evaluate(
            "() => fetch('/tab-profiles', { cache: 'no-store' }).then((r) => r.json())",
            None::<&()>,
        )
        .await?;
    Ok(config
        .profiles
        .into_iter()
        .map(|profile| profile.name)
        .collect())
}

#[tokio::test]
async fn service_worker_serves_fresh_profiles_after_another_device_writes() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_pwa_freshness").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: Vec::new(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;

        // Interception only starts once the worker controls the page, and
        // interception is what the bug depends on.
        poll::until(
            "the service worker to control the page",
            Duration::from_secs(15),
            || async {
                let controlled: bool = page
                    .evaluate(
                        "async () => {
                            await navigator.serviceWorker?.ready;
                            return navigator.serviceWorker?.controller != null;
                        }",
                        None::<&()>,
                    )
                    .await?;
                Ok(controlled)
            },
        )
        .await?;

        // Prime whatever cache the worker would populate for the API GET.
        assert_eq!(profiles_through_page(page).await?, ["work"]);

        // Another device writes straight to the server, bypassing this page's
        // service worker entirely.
        let response = reqwest::Client::new()
            .post(server.url("/tab-profiles"))
            .json(&serde_json::json!({ "name": "personal" }))
            .send()
            .await?;
        assert!(
            response.status().is_success(),
            "seeding a second profile failed with {}",
            response.status()
        );

        // A cache-first worker returns the pinned ["work"] here, which is the
        // reported symptom.
        let seen = profiles_through_page(page).await?;
        assert!(
            seen.iter().any(|name| name == "personal"),
            "the phone kept a stale profile list: {seen:?}"
        );
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
