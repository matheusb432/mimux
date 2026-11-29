//! The wake relay's page in headless `WebKit` at the iPhone 11's size, against the relay on the
//! loopback address with stand-ins for the phone's networks, looks, and packets: each computer's
//! state in English and Brazilian Portuguese, in Paper while the browser prefers light and Mimux
//! while it prefers dark, a wake's progress and outcome, and the notice once the phone leaves the
//! home network, with a screenshot of each in the directory `just android page-check` names.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use mimux_android::Reach;
use playwright_rs::{
    Playwright, expect,
    protocol::{
        AriaRole, Browser, BrowserContext, BrowserContextOptions, GetByRoleOptions, Locator, Page,
        Viewport,
    },
};

use crate::support::relay_fixture::{CAFE_GATEWAY, RelayFixture};

/// The directory `just android page-check` names for the screenshots.
const SCREENSHOT_DIRECTORY_VARIABLE: &str = "MIMUX_ANDROID_RELAY_PAGE_DIRECTORY";
/// The iPhone 11's screen in CSS pixels, and its pixel ratio.
const IPHONE_VIEWPORT: Viewport = Viewport {
    width: 414,
    height: 896,
};
const IPHONE_PIXEL_RATIO: f64 = 2.0;
/// Outlasts a few of the page's refreshes, which bring each look's and wake's outcome.
const PAGE_WAIT_MAX: Duration = Duration::from_secs(15);
/// Lets the progress bar's transition settle before a screenshot.
const PROGRESS_SETTLE: Duration = Duration::from_secs(2);

/// The words the check looks for in one language.
struct Words {
    locale: &'static str,
    slug: &'static str,
    asleep: &'static str,
    wake_tower: &'static str,
    waking_tower: &'static str,
    awake: &'static str,
    woke_in: &'static str,
    off_home: &'static str,
}

const ENGLISH: Words = Words {
    locale: "en-US",
    slug: "en",
    asleep: "Asleep or off",
    wake_tower: "Wake tower",
    waking_tower: "Waking tower… usually about 30 s",
    awake: "Awake",
    woke_in: "Woke in",
    off_home: "The phone is not on the home Wi-Fi",
};

const PORTUGUESE: Words = Words {
    locale: "pt-BR",
    slug: "pt-BR",
    asleep: "Em suspensão ou desligado",
    wake_tower: "Acordar tower",
    waking_tower: "Acordando tower… costuma levar uns 30 s",
    awake: "Ligado",
    woke_in: "Acordou em",
    off_home: "O celular está fora do Wi-Fi de casa",
};

/// One browser for the whole check, and where its screenshots go.
struct Check {
    url: String,
    browser: Browser,
    output: PathBuf,
}

impl Check {
    /// Opens a page in a context of its own with the language and colour scheme, runs `steps` on
    /// it, and saves a screenshot named `name` whether or not they passed.
    async fn page(
        &self,
        words: &Words,
        scheme: &str,
        name: &str,
        steps: impl AsyncFnOnce(&Page) -> Result<()>,
    ) -> Result<()> {
        let options = BrowserContextOptions::builder()
            .viewport(IPHONE_VIEWPORT)
            .device_scale_factor(IPHONE_PIXEL_RATIO)
            .is_mobile(true)
            .has_touch(true)
            .locale(words.locale.to_owned())
            .color_scheme(scheme.to_owned())
            .build();
        let context: BrowserContext = self.browser.new_context_with_options(options).await?;
        let page = context.new_page().await?;
        let outcome = match page.goto(&self.url, None).await {
            Ok(_) => steps(&page).await,
            Err(error) => Err(error.into()),
        };
        let shot = self.output.join(format!("{name}.png"));
        let captured = page.screenshot_to_file(&shot, None).await;
        let closed = context.close().await;
        outcome.with_context(|| format!("{name}; see {}", shot.display()))?;
        captured.with_context(|| format!("capturing {}", shot.display()))?;
        closed.context("closing the browser context")
    }
}

fn button(page: &Page, name: &str) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(name).exact(true)),
    )
}

async fn shows(page: &Page, text: &str) -> Result<()> {
    expect(page.locator("#computers"))
        .with_timeout(PAGE_WAIT_MAX)
        .to_contain_text(text)
        .await?;
    Ok(())
}

async fn tower_asleep_and_gus_awake(page: &Page, words: &Words) -> Result<()> {
    shows(page, words.asleep).await?;
    shows(page, words.awake).await?;
    expect(button(page, words.wake_tower))
        .to_be_enabled()
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "needs WebKit from `just install-browsers`; `just android page-check` runs it"]
async fn the_page_shows_and_wakes_in_both_languages_and_colour_schemes_at_iphone_size() {
    let output = std::env::var_os(SCREENSHOT_DIRECTORY_VARIABLE)
        .map(PathBuf::from)
        .unwrap();
    run(&output).await.unwrap();
}

async fn run(output: &Path) -> Result<()> {
    if output.exists() {
        fs::remove_dir_all(output)?;
    }
    fs::create_dir_all(output)?;
    let fixture = RelayFixture::start()?;
    let url = format!("http://{}/", fixture.listening()?);
    let playwright = Playwright::launch()
        .await
        .context("launching the Playwright driver")?;
    let browser = playwright
        .webkit()
        .launch()
        .await
        .context("launching WebKit; install it with `just install-browsers webkit`")?;
    let check = Check {
        url,
        browser,
        output: output.to_owned(),
    };
    let outcome = journey(&check, &fixture).await;
    let closed = check.browser.close().await;
    let shut_down = playwright.shutdown().await;
    outcome?;
    closed.context("closing WebKit")?;
    shut_down.context("shutting the Playwright driver down")
}

async fn journey(check: &Check, fixture: &RelayFixture) -> Result<()> {
    for words in [&ENGLISH, &PORTUGUESE] {
        for scheme in ["light", "dark"] {
            let name = format!("{}-{scheme}-asleep", words.slug);
            check
                .page(words, scheme, &name, async |page| {
                    tower_asleep_and_gus_awake(page, words).await
                })
                .await?;
        }
    }

    check
        .page(&ENGLISH, "light", "en-light-woke", async |page| {
            tower_asleep_and_gus_awake(page, &ENGLISH).await?;
            button(page, ENGLISH.wake_tower).click(None).await?;
            shows(page, ENGLISH.waking_tower).await?;
            tokio::time::sleep(PROGRESS_SETTLE).await;
            page.screenshot_to_file(&check.output.join("en-light-waking.png"), None)
                .await?;
            fixture.set_reach("tower.test", Reach::Answered);
            shows(page, ENGLISH.woke_in).await
        })
        .await?;
    if fixture.sent().is_empty() {
        bail!("the page's wake sent no packet");
    }
    check
        .page(&PORTUGUESE, "dark", "pt-BR-dark-woke", async |page| {
            shows(page, PORTUGUESE.woke_in).await?;
            expect(button(page, PORTUGUESE.wake_tower))
                .to_have_count(0)
                .await?;
            Ok(())
        })
        .await?;

    fixture.set_reach("tower.test", Reach::Silent);
    fixture.set_gateway(CAFE_GATEWAY)?;
    for (words, scheme) in [(&ENGLISH, "dark"), (&PORTUGUESE, "light")] {
        let name = format!("{}-{scheme}-off-home", words.slug);
        check
            .page(words, scheme, &name, async |page| {
                shows(page, words.off_home).await?;
                expect(button(page, words.wake_tower))
                    .with_timeout(PAGE_WAIT_MAX)
                    .to_be_disabled()
                    .await?;
                Ok(())
            })
            .await?;
    }
    Ok(())
}
