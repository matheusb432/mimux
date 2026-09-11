use anyhow::{Context as _, Result, ensure};
use mimux_client::request;
use mimux_e2e::{
    app::{self, ServerOptions},
    browser,
    evidence::Recording,
};
use mimux_wire::pb;
use playwright_rs::expect;

use crate::support::{Spec, filter_has_text, get_button};

#[tokio::test]
async fn local_setup_pairs_a_phone_over_lan_and_revokes_it() -> Result<()> {
    let Some(spec) = Spec::start("connections_setup").await? else {
        return Ok(());
    };
    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let grant = server
            .client()
            .await?
            .connections()
            .issue_pairing_credential(request(pb::IssuePairingCredentialRequest {
                origin: server.origin(),
            }))
            .await?
            .into_inner();
        let setup_url = grant.url.replace("/#pair=", "/settings/connections#setup=");
        let page = &spec.session.page;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 1280,
            height: 900,
        })
        .await?;
        reject_invalid_pairing(page, &server.origin()).await?;
        page.goto(&setup_url, None).await?;
        expect(page.get_by_label("Local network access", true))
            .to_be_visible()
            .await?;
        ensure!(
            !page.url().contains('#'),
            "setup credential remains in the URL"
        );
        page.get_by_label("Local network access", true)
            .click(None)
            .await?;
        expect(get_button(page, "Pair a device"))
            .to_be_visible()
            .await?;
        get_button(page, "Pair a device").click(None).await?;
        expect(page.get_by_test_id("pairing-code"))
            .to_be_visible()
            .await?;
        let url = page
            .get_by_test_id("pairing-url")
            .text_content()
            .await?
            .context("pairing URL is absent")?;
        Recording::new(&spec.session, "connections_lan_qr")
            .finish(true)
            .await?;
        let phone = pair_phone_over_lan(&url, true).await?;
        expect(page.get_by_test_id("pairing-complete"))
            .to_have_text("Journey phone is paired")
            .await?;
        let device = filter_has_text(&page.locator(".connection-device"), "Journey phone");
        expect(device.clone()).to_be_visible().await?;
        get_button(&phone.page, "Settings").click(None).await?;
        Recording::new(&phone, "connections_phone_paired")
            .finish(true)
            .await?;
        crate::support::get_button_within(&device, "Revoke")
            .click(None)
            .await?;
        expect(device).to_have_count(0).await?;
        phone.page.reload(None).await?;
        phone
            .page
            .locator(".connection-notice")
            .get_by_text("Connections", true)
            .click(None)
            .await?;
        get_button(&phone.page, "Continue in browser")
            .click(None)
            .await?;
        expect(phone.page.get_by_text("Connect to your computer", true))
            .to_be_visible()
            .await?;
        phone.context.close().await?;
        get_button(page, "Pair a device").click(None).await?;
        let qr_url = page
            .get_by_test_id("pairing-url")
            .text_content()
            .await?
            .context("pairing URL is absent")?;
        let qr_phone = pair_phone_over_lan(&qr_url, false).await?;
        qr_phone.context.close().await?;
        page.get_by_label("Local network access", true)
            .click(None)
            .await?;
        expect(page.get_by_label("Local network access", true))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn reject_invalid_pairing(page: &playwright_rs::protocol::Page, origin: &str) -> Result<()> {
    page.goto(&format!("{origin}/#pair={}", "0".repeat(64)), None)
        .await?;
    get_button(page, "Pair browser").click(None).await?;
    expect(page.get_by_role(playwright_rs::protocol::AriaRole::Alert, None))
        .to_have_text("The pairing code is invalid, expired, or already used. Generate a new code.")
        .await?;
    get_button(page, "Back").click(None).await?;
    expect(page.get_by_text("Connect phone", true))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn pair_phone_over_lan(url: &str, manual: bool) -> Result<browser::Session> {
    let phone = browser::open().await?;
    let (origin, code) = url.split_once("/#pair=").context("missing pairing code")?;
    ensure!(
        code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()),
        "pairing code must contain six digits"
    );
    phone
        .page
        .goto(if manual { origin } else { url }, None)
        .await?;
    expect(phone.page.get_by_test_id("install-before-pairing"))
        .to_be_visible()
        .await?;
    expect(phone.page.get_by_label("Pairing code", true))
        .to_have_count(0)
        .await?;
    Recording::new(&phone, "connections_install_first")
        .finish(true)
        .await?;
    get_button(&phone.page, "Continue in browser")
        .click(None)
        .await?;
    if manual {
        phone
            .page
            .get_by_label("Pairing code", true)
            .fill(code, None)
            .await?;
    }
    expect(get_button(&phone.page, "Pair browser"))
        .to_be_visible()
        .await?;
    ensure!(
        !phone.page.url().contains('#'),
        "phone credential remains in the URL"
    );
    phone
        .page
        .get_by_label("Browser name", true)
        .fill("Journey phone", None)
        .await?;
    Recording::new(&phone, "connections_phone_confirmation")
        .finish(true)
        .await?;
    get_button(&phone.page, "Pair browser").click(None).await?;
    expect(get_button(&phone.page, "Settings"))
        .to_be_visible()
        .await?;
    let cookies = phone.context.cookies(None).await?;
    let cookie = cookies
        .iter()
        .find(|cookie| cookie.name == "mimux_session")
        .context("phone pairing did not set a cookie")?;
    ensure!(
        cookie.http_only && cookie.same_site.as_deref() == Some("Strict"),
        "pairing cookie lacks browser protections"
    );
    phone.page.reload(None).await?;
    expect(get_button(&phone.page, "Settings"))
        .to_be_visible()
        .await?;
    Ok(phone)
}
