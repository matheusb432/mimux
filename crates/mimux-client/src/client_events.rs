//! The client events a server keeps, read with validated values out.

use mimux_models::connections::{
    PairedDeviceId,
    client_event::{
        CLIENT_EVENTS_STORED_MAX, ClientEventPageSize, ClientEventTime, StoredClientEvent,
    },
};
use mimux_wire::pb;
use tonic::Status;

use crate::{MimuxClient, request};

/// Bounds the pages one listing reads to those that hold every event a server keeps.
const CLIENT_EVENT_PAGES_MAX: u32 =
    CLIENT_EVENTS_STORED_MAX.div_ceil(ClientEventPageSize::MAX.get());

/// The events one listing read, newest first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClientEventListing {
    pub events: Vec<StoredClientEvent>,
    /// Kept events the server could not read, such as kinds a newer server recorded.
    pub unreadable: u32,
}

impl MimuxClient {
    /// The kept events of `device`, or of every device, that happened at or after `since`; an
    /// event the server sent invalid fails the listing as data loss.
    pub async fn list_client_events_since(
        &self,
        since: ClientEventTime,
        device: Option<&PairedDeviceId>,
    ) -> Result<ClientEventListing, Status> {
        let mut listing = ClientEventListing::default();
        let mut page_token = None;
        for _ in 0..CLIENT_EVENT_PAGES_MAX {
            let page = self
                .connections()
                .list_client_events(request(pb::ListClientEventsRequest {
                    page_size: ClientEventPageSize::MAX.get(),
                    page_token: page_token.take(),
                    device_id: device.map(|device| device.as_str().to_owned()),
                    since_unix_ms: Some(since.unix_millis()),
                }))
                .await?
                .into_inner();
            listing.unreadable = listing.unreadable.saturating_add(page.unreadable);
            let events = page
                .events
                .into_iter()
                .map(StoredClientEvent::try_from)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| {
                    Status::data_loss(format!("the server sent an invalid client event: {error}"))
                })?;
            listing.events.extend(events);
            if page.next_page_token.is_empty() {
                break;
            }
            page_token = Some(page.next_page_token);
        }
        Ok(listing)
    }
}
