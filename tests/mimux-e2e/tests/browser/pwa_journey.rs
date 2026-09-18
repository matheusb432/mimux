//! Fresh server data through the installed service-worker client.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use mimux_client::request;
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ProfileSeed, ServerOptions},
    handles, poll,
    spec::Spec,
};
use mimux_wire::pb::CreateProfileRequest;
use playwright_rs::{expect, protocol::BrowserContext};

use crate::support::get_button;

async fn wait_for_service_worker(context: &BrowserContext) -> Result<()> {
    let service_worker_seen = Arc::new(AtomicBool::new(false));
    let service_worker_seen_for_event = Arc::clone(&service_worker_seen);
    context
        .on_serviceworker(move |_| {
            service_worker_seen_for_event.store(true, Ordering::SeqCst);
            std::future::ready(Ok(()))
        })
        .await?;
    poll::until_sync(
        "the service worker to register for the installed client",
        Duration::from_secs(15),
        || service_worker_seen.load(Ordering::SeqCst) || !context.service_workers().is_empty(),
    )
    .await
}

/// An installed client observes fresh profile data written by another client.
#[tokio::test]
#[ignore = "Chromium service-worker diagnostic; select explicitly with MIMUX_BROWSER=chromium and --run-ignored only"]
async fn installed_client_reads_fresh_server_profiles() -> Result<()> {
    anyhow::ensure!(
        mimux_e2e::browser::Engine::from_env()? == mimux_e2e::browser::Engine::Chromium,
        "service-worker observation requires MIMUX_BROWSER=chromium"
    );
    let server_options = ServerOptions {
        profile: Some(ProfileSeed {
            profile_name: "work".into(),
            project_ids: Vec::new(),
            file_filter: ProfileFileFilterSeed::ProfileProjects,
        }),
        ..ServerOptions::default()
    };
    let spec = Spec::start("pwa_journey", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        wait_for_service_worker(&spec.session.context).await?;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;

        get_button(page, "Settings").click(None).await?;
        page.locator(handles::PROFILES_SETTINGS_ROW)
            .click(None)
            .await?;
        expect(page.get_by_test_id(&handles::profile_row("work")))
            .to_be_visible()
            .await?;

        server
            .client()
            .await?
            .profiles()
            .create_profile(request(CreateProfileRequest {
                profile_name: "personal".to_owned(),
            }))
            .await?;

        server.authorize(page).await?;

        page.goto(&server.url("/settings/profiles"), None).await?;
        expect(page.get_by_test_id(&handles::profile_row("personal")))
            .to_be_visible()
            .await?;
        spec.session.context.set_offline(true).await?;
        page.reload(None).await?;
        expect(page.get_by_text("Your computer is disconnected", true))
            .to_be_visible()
            .await?;
        page.locator(".connection-notice")
            .get_by_text("Connections", true)
            .click(None)
            .await?;
        expect(page.get_by_text("Your computer is disconnected", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_label("Pairing code", true))
            .to_have_count(0)
            .await?;
        get_button(page, "Back").click(None).await?;
        expect(page.get_by_text("Connect phone", true))
            .to_be_visible()
            .await?;
        page.locator(handles::PROFILES_SETTINGS_ROW)
            .click(None)
            .await?;
        spec.session.context.set_offline(false).await?;
        get_button(page, "Reconnect").click(None).await?;
        expect(page.get_by_test_id(&handles::profile_row("personal")))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
