use axum::extract::ws::WebSocketUpgrade;

use crate::stream::limits::{MAX_FRAME_BYTES, MAX_MESSAGE_BYTES, READ_BUFFER_BYTES};

pub(super) fn configure(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.read_buffer_size(READ_BUFFER_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .max_message_size(MAX_MESSAGE_BYTES)
}
