use anyhow::{Context as _, Result, ensure};
use mimux_client::request;
use mimux_e2e::{
    app::{ServerOptions, ServerProcess},
    browser, handles,
    spec::Spec,
};
use mimux_models::connections::parse_pairing_url;
use mimux_wire::pb;
use playwright_rs::{expect, expect_page};

use crate::support::{filter_has_text, get_button};

#[tokio::test]
async fn local_setup_pairs_a_phone_over_lan_and_revokes_it() -> Result<()> {
    let server_options = ServerOptions::default();
    let spec = Spec::start_with("connections_setup", server_options, |options| {
        options.locale("pt-BR".to_owned())
    })
    .await?;
    let outcome = async {
        let server = &spec.server;
        let setup_url = local_setup_url(server).await?;
        let page = &spec.session.page;
        page.goto(&server.url("/settings/connections"), None)
            .await?;
        expect(page.get_by_test_id("install-before-pairing"))
            .to_be_visible()
            .await?;
        crate::support::capture_form_viewports(page, "connections_install").await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 1280,
            height: 900,
        })
        .await?;
        reject_invalid_pairing(page, &server.origin()).await?;
        page.goto(&setup_url, None).await?;
        expect(page.get_by_label("Acesso pela rede local", true))
            .to_be_visible()
            .await?;
        ensure!(
            !page.url().contains('#'),
            "setup credential remains in the URL"
        );
        crate::support::capture_form_viewports(page, "connections_initial").await?;
        page.get_by_label("Acesso pela rede local", true)
            .click(None)
            .await?;
        expect(get_button(page, "Parear dispositivo"))
            .to_be_visible()
            .await?;
        get_button(page, "Parear dispositivo").click(None).await?;
        expect(page.get_by_test_id("pairing-code"))
            .to_be_visible()
            .await?;
        crate::support::capture_form_viewports(page, "connections_code").await?;
        let url = page
            .get_by_test_id("pairing-url")
            .text_content()
            .await?
            .context("pairing URL is absent")?;
        let phone = pair_phone_over_lan(&url, true).await?;
        expect(page.get_by_test_id("pairing-complete"))
            .to_be_visible()
            .await?;
        let device = filter_has_text(&page.locator(".connection-device"), "Journey phone");
        expect(device.clone()).to_be_visible().await?;
        crate::support::capture_form_viewports(page, "connections_complete").await?;

        pair_another_device_from_phone(&phone, &url).await?;

        crate::support::get_button_within(&device, "Revogar")
            .click(None)
            .await?;
        expect(crate::support::dialog(page)).to_be_visible().await?;
        crate::support::capture_form_viewports(page, "connections_revoke").await?;
        get_button(page, "Revogar acesso").click(None).await?;
        expect(device).to_have_count(0).await?;
        phone.page.reload(None).await?;
        expect(phone.page.locator(handles::CONNECTION_STATUS))
            .to_have_attribute("data-connection-state", "unpaired")
            .await?;
        expect(phone.page.get_by_label("Pairing code", true))
            .to_be_visible()
            .await?;
        crate::support::capture_form_viewports(&phone.page, "connections_revoked").await?;
        phone.close().await?;
        page.get_by_label("Acesso pela rede local", true)
            .click(None)
            .await?;
        expect(page.get_by_label("Acesso pela rede local", true))
            .to_be_visible()
            .await?;
        let local = filter_has_text(&page.locator(".connection-device"), "Local browser");
        crate::support::get_button_within(&local, "Revogar")
            .click(None)
            .await?;
        get_button(page, "Revogar acesso").click(None).await?;
        expect(page.get_by_label("Código de pareamento", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_label("Código de pareamento", true))
            .to_have_value("")
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

/// Issues a loopback setup code and returns the Connections link `mimux connect` would open.
async fn local_setup_url(server: &ServerProcess) -> Result<String> {
    let grant = server
        .client()
        .await?
        .connections()
        .issue_pairing_credential(request(pb::IssuePairingCredentialRequest {
            origin: server.origin(),
        }))
        .await?
        .into_inner();
    Ok(format!(
        "{}/settings/connections#setup={}",
        grant.origin, grant.credential
    ))
}

async fn pair_another_device_from_phone(phone: &browser::Session, url: &str) -> Result<()> {
    let (origin, _) = parse_pairing_url(url).context("missing phone origin")?;
    phone
        .page
        .goto(&format!("{}/settings/connections", origin.as_str()), None)
        .await?;
    get_button(&phone.page, "Pair a device").click(None).await?;
    let url = phone
        .page
        .get_by_test_id("pairing-url")
        .text_content()
        .await?
        .context("pairing URL is absent")?;
    let paired = pair_phone_over_lan(&url, false).await?;
    expect(phone.page.get_by_test_id("pairing-complete"))
        .to_be_visible()
        .await?;
    crate::support::capture_form_viewports(&phone.page, "connections_lan_complete").await?;
    paired.close().await
}

async fn reject_invalid_pairing(page: &playwright_rs::protocol::Page, origin: &str) -> Result<()> {
    page.goto(&format!("{origin}/#pair={}", "0".repeat(64)), None)
        .await?;
    get_button(page, "Parear navegador").click(None).await?;
    expect(page.locator(".connection-error"))
        .to_be_visible()
        .await?;
    get_button(page, "Voltar").click(None).await?;
    expect_page(page)
        .to_have_url(&format!("{origin}/settings"))
        .await?;
    Ok(())
}

async fn pair_phone_over_lan(url: &str, manual: bool) -> Result<browser::Session> {
    let phone = browser::open().await?;
    let (origin, code) = parse_pairing_url(url).context("missing pairing code")?;
    ensure!(
        code.expose().len() == 6,
        "pairing code must contain six digits"
    );
    phone
        .page
        .goto(if manual { origin.as_str() } else { url }, None)
        .await?;
    if manual {
        phone
            .page
            .get_by_label("Pairing code", true)
            .fill(code.expose(), None)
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
        .fill(if manual { "Journey phone" } else { "QR phone" }, None)
        .await?;
    crate::support::capture_form_viewports(&phone.page, "browser_pairing").await?;
    phone
        .page
        .get_by_label("Browser name", true)
        .press("Enter", None)
        .await?;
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
