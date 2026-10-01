//! Browser console capture.
//!
//! Several specs assert the application logged no errors while a flow ran. A
//! console error is a real regression signal here: the client is a wasm
//! application, so a panic or a failed binding surfaces as a console error long
//! before it changes the DOM.

use std::sync::Arc;

use anyhow::Result;
use parking_lot::Mutex;
use playwright_rs::protocol::{ConsoleMessage, Page};

/// Error-level console messages the page emitted.
#[derive(Clone, Default)]
pub struct ConsoleErrors {
    messages: Arc<Mutex<Vec<String>>>,
}

fn record_console_message(sink: &ConsoleErrors, message: &ConsoleMessage) {
    let text = message.text();
    if message.type_() == "error" {
        eprintln!("browser console error: {text}");
        sink.messages.lock().push(text.to_owned());
    }
}

impl ConsoleErrors {
    /// Every error message captured so far.
    #[must_use]
    pub fn messages(&self) -> Vec<String> {
        self.messages.lock().clone()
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
        record_console_message(&sink, &message);
        std::future::ready(Ok(()))
    })
    .await?;
    Ok(errors)
}
