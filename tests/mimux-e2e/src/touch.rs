//! Synthetic touch gestures.
//!
//! The phone gestures under test are driven by `TouchEvent`s the browser will
//! not synthesize for a mouse, so the specs dispatch them directly. Centralizing
//! that here keeps the event shape (which `touches` list is empty on `touchend`,
//! which coordinates each phase carries) in one place instead of copied into
//! every spec that scrolls or taps.

use anyhow::Result;
use playwright_rs::protocol::Page;
use serde::Serialize;

/// Builds touch points and events across engines.
///
/// The two engines disagree in exactly two places, both feature-detected rather
/// than branched on a browser name:
///
/// - `Touch` is constructible in Chromium but an illegal constructor in `WebKit`, which keeps
///   Safari's `document.createTouch` instead.
/// - `TouchEvent` is constructible in both, but `WebKit` requires a real `TouchList` for its touch
///   fields where Chromium also accepts an array.
///
/// Building a `TouchList` whenever `document.createTouchList` exists satisfies
/// both.
const TOUCH_SHIM: &str = r"
    const makeTouch = (target, identifier, clientX, clientY) => {
        try {
            return new Touch({ identifier, target, clientX, clientY });
        } catch {
            return document.createTouch(
                window, target, identifier, clientX, clientY, clientX, clientY);
        }
    };
    const makeList = (touches) =>
        typeof document.createTouchList === 'function'
            ? document.createTouchList(...touches)
            : touches;
    const dispatchTouchEvent = (target, type, touches, changed) => {
        target.dispatchEvent(new TouchEvent(type, {
            bubbles: true,
            cancelable: true,
            touches: makeList(touches),
            targetTouches: makeList(touches),
            changedTouches: makeList(changed),
        }));
    };
";

/// The shared dispatcher. Building the touch list per phase is the fiddly part:
/// `touchend` reports empty `touches`/`targetTouches` with the lifted points
/// only in `changedTouches`.
const DISPATCH_BODY: &str = r"
    const target = document.querySelector(gesture.selector);
    if (target === null) throw new Error(`no element for ${gesture.selector}`);
    const box = target.getBoundingClientRect();
    if (gesture.horizontal) {
        const y = box.top + box.height / 2;
        const point = (clientX) =>
            [makeTouch(target, gesture.identifiers[0], clientX, y)];
        const start = point(box.right - 20);
        dispatchTouchEvent(target, 'touchstart', start, start);
        dispatchTouchEvent(target, 'touchend', [], point(box.left + 20));
        return;
    }
    const points = (clientY) => gesture.identifiers.map((identifier, index) => makeTouch(
        target,
        identifier,
        gesture.centeredX
            ? box.left + box.width / 2
            : box.left + gesture.offsetsX[index],
        clientY,
    ));
    const fire = (type, clientY) => {
        const touches = points(clientY);
        dispatchTouchEvent(
            target, type, type === 'touchend' ? [] : touches, touches);
    };
    const startY = box.top + box.height * gesture.startFractionY;
    fire('touchstart', startY);
    for (let step = 1; step <= gesture.steps; step += 1) {
        fire('touchmove', startY + step * gesture.stepY);
    }
    if (gesture.ends) {
        fire('touchend', startY + gesture.steps * gesture.stepY);
    }
";

/// One gesture's parameters, resolved against the target's bounding box in
/// the page rather than in Rust, so coordinates follow the rendered layout.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GestureArg<'a> {
    selector: &'a str,
    identifiers: &'a [u32],
    offsets_x: &'a [f64],
    /// Ignores `offsets_x` and centers every finger horizontally.
    centered_x: bool,
    /// Sweeps right-to-left across the target instead of moving vertically.
    horizontal: bool,
    start_fraction_y: f64,
    step_y: f64,
    steps: u32,
    ends: bool,
}

async fn dispatch(page: &Page, gesture: &GestureArg<'_>) -> Result<()> {
    let expression = format!("(gesture) => {{{TOUCH_SHIM}{DISPATCH_BODY}}}");
    page.evaluate::<GestureArg, serde_json::Value>(&expression, Some(gesture))
        .await?;
    Ok(())
}

/// A two-finger upward swipe starting near the bottom of `selector`.
///
/// # Errors
///
/// Returns an error when the element is missing or the page rejects the events.
pub async fn swipe_up_two_fingers(page: &Page, selector: impl Into<String>) -> Result<()> {
    let selector = selector.into();
    dispatch(
        page,
        &GestureArg {
            selector: &selector,
            identifiers: &[1, 2],
            centered_x: false,
            horizontal: false,
            offsets_x: &[40.0, 80.0],
            start_fraction_y: 0.8,
            step_y: -20.0,
            steps: 6,
            ends: true,
        },
    )
    .await
}

/// A single-finger tap on `selector` through Playwright's typed touchscreen API.
///
/// # Errors
///
/// Returns an error when the element is missing or the page rejects the events.
pub async fn tap(page: &Page, selector: impl Into<String>) -> Result<()> {
    let selector = selector.into();
    page.locator(selector).tap(None).await?;
    Ok(())
}

/// Presses the middle of `selector` and leaves the finger down.
///
/// # Errors
///
/// Returns an error when the element is missing or the page rejects the event.
pub async fn press_holding(page: &Page, selector: impl Into<String>) -> Result<()> {
    let selector = selector.into();
    dispatch(
        page,
        &GestureArg {
            selector: &selector,
            identifiers: &[7],
            centered_x: true,
            horizontal: false,
            offsets_x: &[0.0],
            start_fraction_y: 0.5,
            step_y: 0.0,
            steps: 0,
            ends: false,
        },
    )
    .await
}

/// Presses the middle of `selector` and drags down `distance_y`, leaving the
/// finger down so a spec can assert mid-drag. Finish with [`release`].
///
/// # Errors
///
/// Returns an error when the element is missing or the page rejects the events.
pub async fn drag_down_holding(
    page: &Page,
    selector: impl Into<String>,
    distance_y: f64,
) -> Result<()> {
    let selector = selector.into();
    dispatch(
        page,
        &GestureArg {
            selector: &selector,
            identifiers: &[9],
            centered_x: true,
            horizontal: false,
            offsets_x: &[0.0],
            start_fraction_y: 0.5,
            step_y: distance_y,
            steps: 1,
            ends: false,
        },
    )
    .await
}

/// Lifts a finger left down by [`drag_down_holding`].
///
/// # Errors
///
/// Returns an error when the element is missing or the page rejects the event.
pub async fn release(page: &Page, selector: impl Into<String>) -> Result<()> {
    let selector = selector.into();
    let expression = format!(
        "(selector) => {{{TOUCH_SHIM}
            const target = document.querySelector(selector);
            if (target === null) throw new Error(`no element for ${{selector}}`);
            dispatchTouchEvent(target, 'touchend', [], []);
        }}"
    );
    page.evaluate::<String, serde_json::Value>(&expression, Some(&selector))
        .await?;
    Ok(())
}

/// A right-to-left swipe across `selector`, the gesture that advances to the
/// next terminal session.
///
/// # Errors
///
/// Returns an error when the element is missing or the page rejects the events.
pub async fn swipe_left(page: &Page, selector: impl Into<String>) -> Result<()> {
    let selector = selector.into();
    dispatch(
        page,
        &GestureArg {
            selector: &selector,
            identifiers: &[1],
            centered_x: false,
            horizontal: true,
            offsets_x: &[0.0],
            start_fraction_y: 0.5,
            step_y: 0.0,
            steps: 0,
            ends: true,
        },
    )
    .await
}
