//! Fresh server data through the installed service-worker client.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use mimux_client::{MimuxClient, request};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ProfileSeed, ServerOptions},
    handles, poll,
};
use mimux_wire::v1::CreateProfileRequest;
use playwright_rs::{expect, protocol::BrowserContext};

use crate::support::{Spec, get_button};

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
async fn installed_client_reads_fresh_server_profiles() -> Result<()> {
    let Some(spec) = Spec::start("pwa_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_ids: Vec::new(),
                file_filter: ProfileFileFilterSeed::ProfileProjects,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        wait_for_service_worker(&spec.session.context).await?;
        page.goto(&server.origin(), None).await?;

        get_button(page, "Settings").click(None).await?;
        page.locator(handles::PROFILES_SETTINGS_ROW)
            .click(None)
            .await?;
        expect(page.get_by_test_id(&handles::profile_row("work")))
            .to_be_visible()
            .await?;

        MimuxClient::connect(server.origin())
            .await?
            .profiles()
            .create_profile(request(CreateProfileRequest {
                profile_name: "personal".to_owned(),
            }))
            .await?;

        page.goto(&server.url("/settings/profiles"), None).await?;
        expect(page.get_by_test_id(&handles::profile_row("personal")))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
