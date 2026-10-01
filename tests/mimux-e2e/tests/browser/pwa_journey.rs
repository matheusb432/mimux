//! Fresh server data through the installed service-worker client.

use std::{
    collections::HashMap,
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
use playwright_rs::{
    expect, expect_page,
    protocol::{AriaRole, BrowserContext, GetByRoleOptions},
};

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

        page.locator(handles::TERMINAL_PROFILE_SWITCHER)
            .click(None)
            .await?;
        expect(page.get_by_role(
            AriaRole::Radio,
            Some(GetByRoleOptions::default().name("work").exact(true)),
        ))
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

        page.goto(&server.origin(), None).await?;
        page.locator(handles::TERMINAL_PROFILE_SWITCHER)
            .click(None)
            .await?;
        expect(page.get_by_role(
            AriaRole::Radio,
            Some(GetByRoleOptions::default().name("personal").exact(true)),
        ))
        .to_be_visible()
        .await?;
        spec.session.context.set_offline(true).await?;
        page.reload(None).await?;
        let notice = page.locator(".connection-notice");
        expect(notice.clone())
            .to_have_attribute("data-connection-state", "disconnected")
            .await?;
        notice.get_by_text("Connections", true).click(None).await?;
        expect(page.locator(handles::CONNECTION_STATUS))
            .to_have_attribute("data-connection-state", "disconnected")
            .await?;
        expect(page.get_by_label("Pairing code", true))
            .to_have_count(0)
            .await?;
        get_button(page, "Back").click(None).await?;
        expect_page(page)
            .to_have_url(&server.url("/settings"))
            .await?;
        get_button(page, "Back").click(None).await?;
        spec.session.context.set_offline(false).await?;
        get_button(page, "Reconnect").click(None).await?;
        page.locator(handles::TERMINAL_PROFILE_SWITCHER)
            .click(None)
            .await?;
        expect(page.get_by_role(
            AriaRole::Radio,
            Some(GetByRoleOptions::default().name("personal").exact(true)),
        ))
        .to_be_visible()
        .await?;

        // A failed preview navigation must retain its response under the installed worker.
        page.set_extra_http_headers(HashMap::from([(
            "Referer".to_owned(),
            format!("{}/", server.origin()),
        )]))
        .await?;
        page.goto(&server.url(mimux_wire::file_preview::PATH), None)
            .await?;
        expect(page.get_by_role(AriaRole::Alert, None))
            .to_contain_text("A file path is required.")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
