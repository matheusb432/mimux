//! X startup notification for the windows Clawd launches, after the freedesktop startup
//! notification specification: a launch's ID ends in `_TIME` and the X time of the click that
//! asked for it, which tells the window manager the launched window answers that click and may
//! take the focus. The launcher announces the ID with a `new:` message, hands it to the launched
//! program as `DESKTOP_STARTUP_ID`, and withdraws it with `remove:` once the launch failed.

/// A `ClientMessage` of format 8 carries 20 bytes of a message.
pub(super) const CHUNK_BYTES: usize = 20;
/// The atom of a message's first client message and of every one after it.
pub(super) const BEGIN_ATOM: &str = "_NET_STARTUP_INFO_BEGIN";
pub(super) const CONTINUATION_ATOM: &str = "_NET_STARTUP_INFO";

/// One launch's startup notification ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StartupId(String);

impl StartupId {
    /// The ID of this pet's `sequence`th launch, asked for by a click at `time_ms`.
    pub(super) fn new(launcher_process_id: u32, sequence: u32, time_ms: u32) -> Self {
        Self(format!(
            "mimux-pet-{launcher_process_id}-{sequence}_TIME{time_ms}"
        ))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a launch of `program` announces, on X screen `screen`, for a click at `time_ms`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StartupLaunch<'a> {
    pub(super) id: &'a StartupId,
    pub(super) program: &'a str,
    pub(super) screen: usize,
    pub(super) time_ms: u32,
}

impl StartupLaunch<'_> {
    pub(super) fn new_message(&self) -> String {
        format!(
            "new: ID={} NAME={} BIN={} SCREEN={} TIMESTAMP={}",
            quoted(self.id.as_str()),
            quoted(self.program),
            quoted(self.program),
            self.screen,
            self.time_ms
        )
    }
}

/// Withdraws a launch that failed, so the window manager stops waiting for its window.
pub(super) fn remove_message(id: &StartupId) -> String {
    format!("remove: ID={}", quoted(id.as_str()))
}

/// A value in double quotes, its quotes and backslashes escaped.
fn quoted(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// The client messages' payloads that carry `message`: its bytes and a terminating NUL, the last
/// payload padded with NULs.
pub(super) fn message_chunks(message: &str) -> Vec<[u8; CHUNK_BYTES]> {
    let mut bytes = message.as_bytes().to_vec();
    bytes.push(0);
    bytes
        .chunks(CHUNK_BYTES)
        .map(|chunk| {
            let mut payload = [0; CHUNK_BYTES];
            payload[..chunk.len()].copy_from_slice(chunk);
            payload
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_carries_the_clicks_time_after_time() {
        let id = StartupId::new(4242, 3, 987_654);

        assert_eq!(id.as_str(), "mimux-pet-4242-3_TIME987654");
        assert!(id.as_str().ends_with("_TIME987654"));
    }

    #[test]
    fn messages_quote_their_values() {
        let id = StartupId::new(7, 1, 55);
        let launch = StartupLaunch {
            id: &id,
            program: "mimux-gui",
            screen: 0,
            time_ms: 55,
        };

        assert_eq!(
            launch.new_message(),
            r#"new: ID="mimux-pet-7-1_TIME55" NAME="mimux-gui" BIN="mimux-gui" SCREEN=0 TIMESTAMP=55"#
        );
        assert_eq!(remove_message(&id), r#"remove: ID="mimux-pet-7-1_TIME55""#);
        assert_eq!(quoted(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }

    #[test]
    fn a_message_spans_nul_terminated_chunks_of_twenty_bytes() {
        let chunks = message_chunks("remove: ID=\"abcdefghijk\"");

        assert_eq!(chunks.len(), 2);
        assert_eq!(&chunks[0], b"remove: ID=\"abcdefgh");
        assert_eq!(&chunks[1][..5], b"ijk\"\0");
        assert!(chunks[1][5..].iter().all(|&byte| byte == 0));
        assert_eq!(
            message_chunks("0123456789012345678").len(),
            1,
            "19 bytes and the NUL fill one chunk"
        );
        assert_eq!(message_chunks("01234567890123456789").len(), 2);
    }
}
