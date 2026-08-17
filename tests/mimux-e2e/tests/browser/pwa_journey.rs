//! Fresh server data through the installed service-worker client.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ProfileSeed, ServerOptions},
    handles, poll,
};
use playwright_rs::expect;

use crate::support::{Spec, get_button};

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
        poll::until(
            "the service worker to register for the installed client",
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

        let response = reqwest::Client::new()
            .post(server.url("/profiles"))
            .json(&serde_json::json!({ "profile_name": "personal" }))
            .send()
            .await?;
        anyhow::ensure!(
            response.status().is_success(),
            "the second client could not create a profile: {}",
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
