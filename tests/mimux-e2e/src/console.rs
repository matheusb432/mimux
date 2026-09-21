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

fn record_console_message(sink: &ConsoleErrors, message: &ConsoleMessage) {
    let text = message.text();
    let from_engine = ENGINE_NOTICES.iter().any(|notice| text.contains(notice));
    if message.type_() == "error" && !from_engine {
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

    /// Fails when a captured error does not contain an allowed fragment.
    ///
    /// # Errors
    ///
    /// Returns an error listing every message outside `allowed_fragments`.
    pub fn assert_no_unexpected(&self, allowed_fragments: &[&str]) -> Result<()> {
        let unexpected = self
            .messages()
            .into_iter()
            .filter(|message| {
                !allowed_fragments
                    .iter()
                    .any(|fragment| message.contains(fragment))
            })
            .collect::<Vec<_>>();
        if unexpected.is_empty() {
            return Ok(());
        }
        Err(anyhow::anyhow!(
            "unexpected browser console errors: {unexpected:?}"
        ))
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

#[cfg(test)]
mod tests {
    use super::ConsoleErrors;

    #[test]
    fn allowed_console_errors_do_not_hide_other_failures() {
        let errors = ConsoleErrors::default();
        errors
            .messages
            .lock()
            .extend(["request returned 500".into(), "wasm panic".into()]);

        let result = errors.assert_no_unexpected(&["returned 500"]);

        assert_eq!(
            result.err().map(|error| error.to_string()),
            Some("unexpected browser console errors: [\"wasm panic\"]".into())
        );
    }
}
