//! The service worker must never pin `/profiles`.
//!
//! Profiles live on the server and are shared across devices, so a profile
//! created elsewhere has to appear on the next fetch. A cache-first service
//! worker that pins the endpoint is the device-divergence bug the phone hit.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    browser::Engine,
    handles, poll,
};
use playwright_rs::expect;

use crate::support::{Spec, get_button};

#[tokio::test]
async fn service_worker_serves_fresh_profiles_after_another_device_writes() -> Result<()> {
    if Engine::from_env() == Engine::Webkit {
        eprintln!("skipping profiles_pwa_freshness: WebKit exposes no service worker");
        return Ok(());
    }
    let Some(spec) = Spec::start("profiles_pwa_freshness").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: Vec::new(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let service_worker_seen = Arc::new(AtomicBool::new(false));
        let service_worker_seen_for_event = Arc::clone(&service_worker_seen);
        spec.session
            .context
            .on_serviceworker(move |_| {
                service_worker_seen_for_event.store(true, Ordering::SeqCst);
                async { Ok(()) }
            })
            .await?;

        page.goto(&server.origin(), None).await?;

        // Interception only starts once the worker controls the page, and
        // interception is what the bug depends on.
        poll::until(
            "the service worker to register for the page",
            Duration::from_secs(15),
            || async {
                Ok(service_worker_seen.load(Ordering::SeqCst)
                    || !spec.session.context.service_workers().is_empty())
            },
        )
        .await?;
        page.goto(&server.origin(), None).await?;

        get_button(page, "Settings").click(None).await?;
        page.locator("button:has-text(\"Profiles\")")
            .click(None)
            .await?;
        expect(page.locator(handles::profile_trigger("work")))
            .to_be_visible()
            .await?;

        // Another device writes straight to the server, bypassing this page's
        // service worker entirely.
        let response = reqwest::Client::new()
            .post(server.url("/profiles"))
            .json(&serde_json::json!({ "name": "personal" }))
            .send()
            .await?;
        assert!(
            response.status().is_success(),
            "seeding a second profile failed with {}",
            response.status()
        );

        page.goto(&server.url("/settings/profiles"), None).await?;
        expect(page.locator(handles::profile_trigger("personal")))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
