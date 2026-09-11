//! The browser session a spec runs in.
//!
//! Each spec launches its own driver and browser. That is not a choice: the
//! protocol channels bind to the tokio runtime that launched them, and
//! `#[tokio::test]` builds a fresh runtime per test, so a browser shared across
//! specs is rejected by the crate. Per-spec launch also makes isolation total.

use anyhow::{Context as _, Result};
use playwright_rs::{
    Playwright,
    protocol::{Browser, BrowserContext, Page, Viewport},
};

/// The iPhone 11 viewport the phone-first specs assert against.
pub const PHONE_VIEWPORT: Viewport = Viewport {
    width: 414,
    height: 896,
};

/// Which engine the suite runs against. `WebKit` reproduces iOS Safari, where
/// this application actually ships.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    /// The pinned default.
    Chromium,
    /// Selected by `MIMUX_BROWSER=webkit`.
    Webkit,
}

impl Engine {
    /// Reads the engine from `MIMUX_BROWSER`, defaulting to chromium.
    #[must_use]
    pub fn from_env() -> Self {
        match std::env::var("MIMUX_BROWSER").as_deref() {
            Ok("webkit") => Self::Webkit,
            _ => Self::Chromium,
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

/// A spec's browser: the driver, the browser it launched, an isolated context,
/// and the first page.
///
/// The `Playwright` handle is held because dropping it tears down the driver
/// process the browser talks to.
pub struct Session {
    _playwright: Playwright,
    _browser: Browser,
    /// The context, for storage, offline mode, and tracing.
    pub context: BrowserContext,
    /// The page the spec drives.
    pub page: Page,
}

/// Opens an isolated context sized to the phone viewport, plus its first page.
///
/// # Errors
///
/// Returns an error when the shared browser cannot be launched or the context
/// cannot be created.
pub async fn open() -> Result<Session> {
    open_with(|options| options).await
}

/// Opens an isolated context after applying `configure` to its options, for
/// specs that need touch emulation or a different viewport.
///
/// # Errors
///
/// Returns an error when the shared browser cannot be launched or the context
/// cannot be created.
pub async fn open_with<F>(configure: F) -> Result<Session>
where
    F: FnOnce(
        playwright_rs::protocol::BrowserContextOptionsBuilder,
    ) -> playwright_rs::protocol::BrowserContextOptionsBuilder,
{
    let playwright = Playwright::launch()
        .await
        .context("launching the playwright driver")?;
    let engine = Engine::from_env();
    let browser_type = match engine {
        Engine::Chromium => playwright.chromium(),
        Engine::Webkit => playwright.webkit(),
    };
    let browser = browser_type
        .launch()
        .await
        .with_context(|| format!("launching {}", engine.name()))?;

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
        _playwright: playwright,
        _browser: browser,
        context,
        page,
    })
}
