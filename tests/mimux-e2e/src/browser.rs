//! The browser session a spec runs in.
//!
//! Each journey runs in its own Nextest process with an isolated driver and context.

use anyhow::{Context as _, Result, bail, ensure};
use playwright_rs::{
    Playwright,
    protocol::{Browser, BrowserContext, Page, Viewport},
};

/// The default phone viewport.
pub const PHONE_VIEWPORT: Viewport = Viewport {
    width: 414,
    height: 896,
};

/// Browser engine for a run. `Chromium` exercises the complete WebTransport application.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    /// The default engine, including WebTransport.
    Chromium,
    /// Available for isolated UI diagnostics; Linux `WebKit` has no WebTransport.
    Webkit,
}

impl Engine {
    /// Reads `MIMUX_BROWSER`, defaulting to `Chromium` and rejecting unknown engines.
    pub fn from_env() -> Result<Self> {
        match std::env::var("MIMUX_BROWSER") {
            Ok(value) => value.parse(),
            Err(std::env::VarError::NotPresent) => Ok(Self::Chromium),
            Err(error) => Err(error).context("reading MIMUX_BROWSER"),
        }
    }

    /// The engine's `playwright` name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Chromium => "chromium",
            Self::Webkit => "webkit",
        }
    }
}

impl std::str::FromStr for Engine {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "webkit" => Ok(Self::Webkit),
            "chromium" => Ok(Self::Chromium),
            _ => bail!("unsupported MIMUX_BROWSER {value:?}; use webkit or chromium"),
        }
    }
}

/// A spec's browser: the driver, the browser it launched, an isolated context,
/// and the first page.
///
/// The `Playwright` handle is held because dropping it tears down the driver
/// process the browser talks to.
pub struct Session {
    playwright: Playwright,
    browser: Browser,
    /// The selected engine.
    pub engine: Engine,
    /// The context, for storage, offline mode, and tracing.
    pub context: BrowserContext,
    /// The page the spec drives.
    pub page: Page,
}

/// Opens an isolated context sized to the phone viewport, plus its first page.
///
/// # Errors
///
/// Returns an error when the browser cannot be launched or the context
/// cannot be created.
pub async fn open() -> Result<Session> {
    open_with(|options| options).await
}

/// Opens an isolated context after applying `configure` to its options, for
/// specs that need touch emulation or a different viewport.
///
/// # Errors
///
/// Returns an error when the browser cannot be launched or the context
/// cannot be created.
pub async fn open_with<F>(configure: F) -> Result<Session>
where
    F: FnOnce(
        playwright_rs::protocol::BrowserContextOptionsBuilder,
    ) -> playwright_rs::protocol::BrowserContextOptionsBuilder,
{
    open_with_engine(Engine::from_env()?, configure).await
}

/// Reads the Chromium version a browser benchmark report records for baseline compatibility.
///
/// # Errors
///
/// Returns an error when `MIMUX_BROWSER` selects another engine or Chromium cannot launch.
pub async fn chromium_version() -> Result<String> {
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "browser benchmark reports require MIMUX_BROWSER=chromium"
    );
    let probe = open_with_engine(Engine::Chromium, |options| options).await?;
    let version = probe.browser.version().to_owned();
    probe.close().await?;
    Ok(version)
}

pub(crate) async fn open_with_engine<F>(engine: Engine, configure: F) -> Result<Session>
where
    F: FnOnce(
        playwright_rs::protocol::BrowserContextOptionsBuilder,
    ) -> playwright_rs::protocol::BrowserContextOptionsBuilder,
{
    let playwright = Playwright::launch()
        .await
        .context("launching the playwright driver")?;
    let browser_type = match engine {
        Engine::Chromium => playwright.chromium(),
        Engine::Webkit => playwright.webkit(),
    };
    let browser = browser_type.launch().await.with_context(|| {
        format!(
            "launching {}; install its matching browser with `just install-browsers {}`",
            engine.name(),
            engine.name()
        )
    })?;

    // Touch emulation is not decoration: WebKit only exposes the `Touch` and
    // `TouchEvent` constructors on a touch-enabled context, so the gesture
    // specs cannot synthesize input without it. Chromium exposes them either
    // way, which hides the difference until the suite runs on WebKit.
    let options = configure(
        playwright_rs::protocol::BrowserContextOptions::builder()
            .viewport(PHONE_VIEWPORT)
            .has_touch(true)
            .is_mobile(true),
    )
    .build();
    let context = browser
        .new_context_with_options(options)
        .await
        .context("creating an isolated browser context")?;
    let page = context.new_page().await.context("opening the first page")?;
    Ok(Session {
        playwright,
        browser,
        engine,
        context,
        page,
    })
}

impl Session {
    /// Opens browser-wide Chromium diagnostics, including renderer process identity.
    ///
    /// # Errors
    ///
    /// Returns an error for other engines or when the diagnostic session cannot open.
    pub async fn browser_cdp_session(&self) -> Result<playwright_rs::protocol::CDPSession> {
        self.browser
            .new_browser_cdp_session()
            .await
            .context("opening Chromium browser diagnostics")
    }

    /// Closes the browser resources and asynchronously shuts down the driver.
    pub async fn close(self) -> Result<()> {
        let context = self.context.close().await;
        let browser = self.browser.close().await;
        let driver = self.playwright.shutdown().await;
        context.context("closing the browser context")?;
        browser.context("closing the browser")?;
        driver.context("shutting down the Playwright driver")
    }
}
