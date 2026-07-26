//! Browser console capture.
//!
//! Several specs assert the application logged no errors while a flow ran. A
//! console error is a real regression signal here: the client is a wasm
//! application, so a panic or a failed binding surfaces as a console error long
//! before it changes the DOM.

use std::sync::{Arc, Mutex};

use anyhow::Result;
use playwright_rs::protocol::Page;

/// Notices the browser engine itself emits at error level, which say nothing
/// about the application.
///
/// `WebKit` does not implement the `interactive-widget` viewport key and reports
/// that as a console error. The key is deliberate: Chromium honors it to keep
/// the soft keyboard from resizing the layout. Silencing the engine here is the
/// right layer; dropping the key from production to quiet a test would change
/// phone behavior.
const ENGINE_NOTICES: &[&str] = &["Viewport argument key \"interactive-widget\""];

/// Error-level console messages the page emitted.
#[derive(Clone, Default)]
pub struct ConsoleErrors {
    messages: Arc<Mutex<Vec<String>>>,
}

impl ConsoleErrors {
    /// Every error message captured so far.
    #[must_use]
    pub fn messages(&self) -> Vec<String> {
        self.messages
            .lock()
            .expect("console buffer poisoned")
            .clone()
    }

    /// Fails with the captured messages when the page logged any error.
    ///
    /// # Errors
    ///
    /// Returns an error listing every captured message.
    pub fn assert_silent(&self) -> Result<()> {
        let messages = self.messages();
        if messages.is_empty() {
            return Ok(());
        }
        Err(anyhow::anyhow!("browser console errors: {messages:?}"))
    }
}

/// Starts capturing error-level console messages from `page`.
///
/// # Errors
///
/// Returns an error when the page rejects the event registration.
pub async fn capture_errors(page: &Page) -> Result<ConsoleErrors> {
    let errors = ConsoleErrors::default();
    let sink = errors.clone();
    page.on_console(move |message| {
        let sink = sink.clone();
        async move {
            let text = message.text();
            let from_engine = ENGINE_NOTICES.iter().any(|notice| text.contains(notice));
            if message.type_() == "error" && !from_engine {
                sink.messages
                    .lock()
                    .expect("console buffer poisoned")
                    .push(text.to_owned());
            }
            Ok(())
        }
    })
    .await?;
    Ok(errors)
}
