//! Notices a server sends on a stream of its own, apart from every subscription, which today say
//! only that its box is going to sleep or shutting down: Chromium reports the connection close that
//! follows as a lost connection, without its code, so the notice is what tells the app why.

use std::cell::RefCell;

use mimux_models::{GatewayMachine, RemoteHostPowerDown, RemoteHostTime};
use mimux_wire::host_power::{
    STREAM_CONNECTION_NOTICE_BYTES_MAX, StreamConnectionNotice, decode_stream_connection_notice,
};
use num_traits::ToPrimitive as _;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{ReadableStream, ReadableStreamDefaultReader};

use crate::shared::web_transport::WebTransport;

/// Bounds the notice streams one connection reads, since a box sends one before it closes.
const NOTICE_STREAMS_PER_SESSION_MAX: usize = 4;

/// The box a session reached said it goes down, as this device received it.
#[derive(Clone, Debug)]
pub(crate) struct GoingDown {
    /// The box the session reached.
    pub(crate) gateway: GatewayMachine,
    pub(crate) down: RemoteHostPowerDown,
    pub(crate) at: RemoteHostTime,
}

thread_local! {
    static SUBSCRIBERS: RefCell<Vec<futures_channel::mpsc::UnboundedSender<GoingDown>>> =
        const { RefCell::new(Vec::new()) };
}

/// Each notice that the box a session reached goes down, from now on.
pub(crate) fn going_down_notices() -> futures_channel::mpsc::UnboundedReceiver<GoingDown> {
    let (sender, receiver) = futures_channel::mpsc::unbounded();
    SUBSCRIBERS.with(|subscribers| subscribers.borrow_mut().push(sender));
    receiver
}

fn announce(going_down: &GoingDown) {
    SUBSCRIBERS.with(|subscribers| {
        subscribers
            .borrow_mut()
            .retain(|subscriber| subscriber.unbounded_send(going_down.clone()).is_ok());
    });
}

/// Reads the notices the server of `transport`, which reached `gateway`, sends until the session
/// ends.
pub(super) async fn follow_notices(transport: WebTransport, gateway: GatewayMachine) {
    let Ok(streams) = transport
        .incoming_unidirectional_streams()
        .get_reader()
        .dyn_into::<ReadableStreamDefaultReader>()
    else {
        return;
    };
    for _ in 0..NOTICE_STREAMS_PER_SESSION_MAX {
        let Some(stream) = next_chunk(&streams).await else {
            return;
        };
        let Some(bytes) = read_notice(stream.unchecked_into::<ReadableStream>()).await else {
            continue;
        };
        if let Ok(StreamConnectionNotice::GoingDown { down, .. }) =
            decode_stream_connection_notice(&bytes)
        {
            announce(&GoingDown {
                gateway: gateway.clone(),
                down,
                at: RemoteHostTime::from_unix_millis(
                    js_sys::Date::now().to_i64().unwrap_or_default(),
                ),
            });
        }
    }
}

/// The next chunk `reader` yields, or `None` once it is done or failed.
async fn next_chunk(reader: &ReadableStreamDefaultReader) -> Option<JsValue> {
    let result = JsFuture::from(reader.read()).await.ok()?;
    let done = js_sys::Reflect::get(&result, &JsValue::from_str("done"))
        .ok()?
        .as_bool()
        == Some(true);
    if done {
        return None;
    }
    js_sys::Reflect::get(&result, &JsValue::from_str("value")).ok()
}

/// The bytes of one notice stream, or `None` for one longer than a notice may be.
async fn read_notice(stream: ReadableStream) -> Option<Vec<u8>> {
    let reader = stream
        .get_reader()
        .dyn_into::<ReadableStreamDefaultReader>()
        .ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = next_chunk(&reader).await {
        let chunk = js_sys::Uint8Array::new(&chunk);
        let length = usize::try_from(chunk.length()).ok()?;
        if bytes.len().saturating_add(length) > STREAM_CONNECTION_NOTICE_BYTES_MAX {
            let _ = reader.cancel();
            return None;
        }
        let start = bytes.len();
        bytes.resize(start + length, 0);
        chunk.copy_to(&mut bytes[start..]);
    }
    Some(bytes)
}
