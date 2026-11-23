//! Answers a browser's authentication check in a server's place, for checks that need the client
//! to see another wire contract, build, or workspace than the isolated server reports.

use anyhow::{Result, bail};
use mimux_client::request;
use mimux_wire::pb;
use prost::Message as _;

use crate::app::ServerProcess;

const GRPC_WEB_MESSAGE_FLAG: u8 = 0;
const GRPC_WEB_TRAILERS_FLAG: u8 = 0x80;
const GRPC_OK_TRAILERS: &[u8] = b"grpc-status:0\r\n";

/// The gRPC-Web body of a successful call that answered `message`; route fetches lose a request's
/// binary body, so a check builds the whole answer instead of rewriting the server's.
#[must_use]
pub fn grpc_web_body(message: &pb::GetConnectionAuthenticationResponse) -> Vec<u8> {
    let mut body = grpc_web_frame(GRPC_WEB_MESSAGE_FLAG, &message.encode_to_vec());
    body.extend(grpc_web_frame(GRPC_WEB_TRAILERS_FLAG, GRPC_OK_TRAILERS));
    body
}

fn grpc_web_frame(flag: u8, payload: &[u8]) -> Vec<u8> {
    let length = u32::try_from(payload.len()).unwrap_or(u32::MAX);
    let mut frame = Vec::with_capacity(5 + payload.len());
    frame.push(flag);
    frame.extend_from_slice(&length.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

/// The device ID of the one browser paired with `server`.
///
/// # Errors
///
/// Returns an error when the server cannot list its paired devices or lists other than one.
pub async fn paired_browser_device_id(server: &ServerProcess) -> Result<String> {
    let devices = server
        .client()
        .await?
        .connections()
        .list_paired_devices(request(pb::ListPairedDevicesRequest {}))
        .await?
        .into_inner()
        .devices;
    match devices.as_slice() {
        [device] => Ok(device.device_id.clone()),
        _ => bail!(
            "expected the one paired browser, found {} devices",
            devices.len()
        ),
    }
}
