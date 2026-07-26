//! WebSocket frame capture.
//!
//! `on_frame_sent` and `on_frame_received` hand every payload over as a
//! `String`, base64-encoding binary frames. The application's control frames
//! are JSON objects, so a payload starting with `{` is text and anything else
//! is a base64 binary frame. That split is total for this wire format.

use std::sync::{Arc, Mutex};

use anyhow::Result;
use base64::Engine as _;
use playwright_rs::protocol::Page;

/// Frames captured in one direction.
#[derive(Clone, Default)]
pub struct Frames {
    text: Arc<Mutex<Vec<String>>>,
    binary: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Frames {
    /// Reports whether any binary frame contains `byte`.
    #[must_use]
    pub fn contains_byte(&self, byte: u8) -> bool {
        self.binary
            .lock()
            .expect("binary frame buffer poisoned")
            .iter()
            .any(|frame| frame.contains(&byte))
    }

    /// Reports whether any binary frame contains `needle` as a subsequence,
    /// for escape sequences such as `\x1b[H`.
    #[must_use]
    pub fn contains_sequence(&self, needle: &[u8]) -> bool {
        self.binary
            .lock()
            .expect("binary frame buffer poisoned")
            .iter()
            .any(|frame| frame.windows(needle.len()).any(|window| window == needle))
    }

    /// Reports whether any text control frame contains `fragment`.
    #[must_use]
    pub fn text_contains(&self, fragment: &str) -> bool {
        self.text
            .lock()
            .expect("text frame buffer poisoned")
            .iter()
            .any(|frame| frame.contains(fragment))
    }

    /// The number of binary frames captured so far, for diagnostics and for
    /// marking a window a later assertion counts from.
    #[must_use]
    pub fn binary_count(&self) -> usize {
        self.binary
            .lock()
            .expect("binary frame buffer poisoned")
            .len()
    }

    /// How many binary frames from `offset` onward contain `needle`.
    ///
    /// Counting frames rather than occurrences matches how the client writes:
    /// one key press is one frame, so the count is the number of presses that
    /// reached the wire.
    #[must_use]
    pub fn count_sequence_from(&self, offset: usize, needle: &[u8]) -> usize {
        self.binary
            .lock()
            .expect("binary frame buffer poisoned")
            .iter()
            .skip(offset)
            .filter(|frame| frame.windows(needle.len()).any(|window| window == needle))
            .count()
    }

    /// How many binary frames contain `needle`.
    #[must_use]
    pub fn count_sequence(&self, needle: &[u8]) -> usize {
        self.count_sequence_from(0, needle)
    }

    /// How many binary frames contain `byte`.
    #[must_use]
    pub fn count_byte(&self, byte: u8) -> usize {
        self.binary
            .lock()
            .expect("binary frame buffer poisoned")
            .iter()
            .filter(|frame| frame.contains(&byte))
            .count()
    }

    /// Reports whether any binary frame from `offset` onward contains `needle`.
    #[must_use]
    pub fn contains_sequence_from(&self, offset: usize, needle: &[u8]) -> bool {
        self.count_sequence_from(offset, needle) > 0
    }

    /// Every text control frame captured so far.
    #[must_use]
    pub fn text_frames(&self) -> Vec<String> {
        self.text
            .lock()
            .expect("text frame buffer poisoned")
            .clone()
    }

    /// Drops every captured frame, so a spec can assert on a fresh window.
    pub fn clear(&self) {
        self.text
            .lock()
            .expect("text frame buffer poisoned")
            .clear();
        self.binary
            .lock()
            .expect("binary frame buffer poisoned")
            .clear();
    }

    fn record(&self, payload: String) {
        if payload.starts_with('{') {
            self.text
                .lock()
                .expect("text frame buffer poisoned")
                .push(payload);
        } else if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&payload) {
            self.binary
                .lock()
                .expect("binary frame buffer poisoned")
                .push(bytes);
        }
    }
}

/// Both directions of a page's WebSocket traffic.
#[derive(Clone, Default)]
pub struct Traffic {
    /// Frames the page sent to the server.
    pub sent: Frames,
    /// Frames the server sent to the page.
    pub received: Frames,
}

/// Starts capturing traffic on any WebSocket the page opens.
///
/// Register this before navigating; a socket opened earlier is not observed.
///
/// # Errors
///
/// Returns an error when the page rejects the event registration.
pub async fn capture(page: &Page) -> Result<Traffic> {
    let traffic = Traffic::default();
    let sink = traffic.clone();
    page.on_websocket(move |socket| {
        let sink = sink.clone();
        async move {
            let sent = sink.sent.clone();
            socket
                .on_frame_sent(move |payload| {
                    let sent = sent.clone();
                    Box::pin(async move {
                        sent.record(payload);
                        Ok(())
                    })
                })
                .await?;
            let received = sink.received.clone();
            socket
                .on_frame_received(move |payload| {
                    let received = received.clone();
                    Box::pin(async move {
                        received.record(payload);
                        Ok(())
                    })
                })
                .await?;
            Ok(())
        }
    })
    .await?;
    Ok(traffic)
}
