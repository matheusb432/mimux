//! Editing keys send once on press and auto-repeat while held.
//!
//! The client sends the key once on press, waits 400 ms, then repeats every
//! 100 ms until release. Every wait here is that behavior under test, not the
//! interface settling, so the durations are explicit rather than polled.

use std::time::Duration;

use anyhow::{Result, bail};
use mimux_e2e::{
    app::{self, ServerOptions},
    handles, poll, ws,
};
use playwright_rs::{
    expect,
    protocol::{Locator, Page},
};

/// Comfortably longer than the 400 ms repeat delay, so a tap that stays inside
/// the delay has provably finished repeating by the time it is counted.
const PAST_REPEAT_DELAY: Duration = Duration::from_millis(700);
/// Long enough after release for any in-flight repeat to land.
const AFTER_RELEASE_SETTLE: Duration = Duration::from_millis(300);
/// A window in which a still-repeating key would produce several more frames.
const REPEAT_WINDOW: Duration = Duration::from_millis(600);
/// How many repeats a hold must produce before it counts as repeating.
const REPEATS_EXPECTED_MIN: usize = 4;

/// The escape sequence the right-arrow key writes.
const RIGHT_ARROW: &[u8] = b"\x1b[C";
/// The byte the backspace key writes.
const BACKSPACE: u8 = 0x7f;

#[tokio::test]
async fn held_arrow_and_backspace_keys_auto_repeat_and_stop_on_release() -> Result<()> {
    let Some(spec) = crate::support::Spec::start("keybar_key_repeat").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let sent = ws::capture(page).await?.sent;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        poll::until_sync(
            "the PTY socket to send its initial resize frame",
            Duration::from_secs(8),
            || sent.text_contains("\"type\":\"resize\""),
        )
        .await?;

        // The keybar only shows while the soft keyboard is open.
        page.evaluate::<(), serde_json::Value>(
            "document.documentElement.style.setProperty('--kb', '320px');
             document.documentElement.dataset.keyboard = 'open';",
            None,
        )
        .await?;

        let right = page.locator(handles::keybar_key("→"));
        expect(right.clone()).to_be_visible().await?;

        // A tap releases well inside the repeat delay, so it sends exactly one.
        right.click(None).await?;
        poll::advance(PAST_REPEAT_DELAY).await;
        assert_eq!(
            sent.count_sequence(RIGHT_ARROW),
            1,
            "a tap must send the key exactly once"
        );

        hold(page, &right, || async {
            poll::until_sync(
                "the held arrow key to repeat",
                Duration::from_secs(5),
                || sent.count_sequence(RIGHT_ARROW) >= REPEATS_EXPECTED_MIN,
            )
            .await
        })
        .await?;

        // Release stops the repeat: the count settles and stays put.
        poll::advance(AFTER_RELEASE_SETTLE).await;
        let settled = sent.count_sequence(RIGHT_ARROW);
        poll::advance(REPEAT_WINDOW).await;
        assert_eq!(
            sent.count_sequence(RIGHT_ARROW),
            settled,
            "the key kept repeating after release"
        );

        // Backspace is a default keybar key and repeats the same way.
        let backspace = page.locator(handles::keybar_key("⌫"));
        expect(backspace.clone()).to_be_visible().await?;
        hold(page, &backspace, || async {
            poll::until_sync(
                "the held backspace key to repeat",
                Duration::from_secs(5),
                || sent.count_byte(BACKSPACE) >= REPEATS_EXPECTED_MIN,
            )
            .await
        })
        .await
    }
    .await;

    spec.finish(outcome).await
}

/// Presses and holds `key`, runs `while_held`, and always releases.
async fn hold<F, Fut>(page: &Page, key: &Locator, while_held: F) -> Result<()>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(box_) = key.bounding_box().await? else {
        bail!("key must be on screen to hold it");
    };
    page.mouse()
        .move_to(box_.x + box_.width / 2.0, box_.y + box_.height / 2.0, None)
        .await?;
    page.mouse().down(None).await?;
    let held = while_held().await;
    page.mouse().up(None).await?;
    held
}
