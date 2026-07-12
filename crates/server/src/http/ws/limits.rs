use axum::extract::ws::WebSocketUpgrade;
pub(super) use transport::limits::{MAX_FRAME_BYTES, MAX_MESSAGE_BYTES, READ_BUFFER_BYTES};

pub(super) fn configure(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.read_buffer_size(READ_BUFFER_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .max_message_size(MAX_MESSAGE_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websocket_policy_pins_buffer_frame_and_message_limits() {
        assert_eq!(READ_BUFFER_BYTES, 8 * 1024);
        assert_eq!(MAX_FRAME_BYTES, 1024 * 1024);
        assert_eq!(MAX_MESSAGE_BYTES, 1024 * 1024);
    }
}
