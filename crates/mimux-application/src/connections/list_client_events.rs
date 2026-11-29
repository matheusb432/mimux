//! Pages the client events this box keeps, latest to happen first.

use mimux_models::{
    MachineName,
    connections::{
        ConnectionLabel, PairedDeviceId,
        client_event::{
            ClientEvent, ClientEventCursor, ClientEventKey, ClientEventPageSize, ClientEventTime,
            PageVisibility, ReportingDevice, StoredClientEvent, StoredClientEventId,
        },
    },
};
use mimux_wire::client_event_fields::decode_client_event_fields;

pub struct ListClientEvents {
    pub device: Option<PairedDeviceId>,
    /// Only events that happened at or after this instant.
    pub since: Option<ClientEventTime>,
    pub page_size: ClientEventPageSize,
    pub after: Option<ClientEventCursor>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ListClientEventsOk {
    pub events: Vec<StoredClientEvent>,
    /// Where the next page starts, when older events match.
    pub next: Option<ClientEventCursor>,
    /// Kept events of this page that this build cannot read, such as kinds a newer one recorded.
    pub unreadable: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum ListClientEventsError {
    #[error("client event storage is unavailable")]
    Database(#[from] sqlx::Error),
}

#[cqrsy::query]
pub async fn execute(
    request: ListClientEvents,
    pool: &sqlx::SqlitePool,
) -> Result<ListClientEventsOk, ListClientEventsError> {
    let device_id = request.device.as_ref().map(PairedDeviceId::as_str);
    let since = request.since.map(ClientEventTime::unix_millis);
    let after_occurred_at = request.after.map(|cursor| cursor.occurred_at.unix_millis());
    let after_id = request.after.map(|cursor| cursor.id.get());
    let fetched = i64::from(request.page_size.get()) + 1;
    let mut rows = sqlx::query!(
        r#"
        SELECT
            event.client_event_id AS "client_event_id!",
            event.device_id,
            device.label AS "device_label?",
            event.event_key,
            event.occurred_at_unix_ms,
            event.received_at_unix_ms,
            event.page_visible AS "page_visible: bool",
            event.gateway,
            event.kind,
            event.detail
        FROM client_event AS event
        LEFT JOIN paired_device AS device ON device.device_id = event.device_id
        WHERE (?1 IS NULL OR event.device_id = ?1)
          AND (?2 IS NULL OR event.occurred_at_unix_ms >= ?2)
          AND (
              ?3 IS NULL
              OR event.occurred_at_unix_ms < ?3
              OR (event.occurred_at_unix_ms = ?3 AND event.client_event_id < ?4)
          )
        ORDER BY event.occurred_at_unix_ms DESC, event.client_event_id DESC
        LIMIT ?5
        "#,
        device_id,
        since,
        after_occurred_at,
        after_id,
        fetched,
    )
    .fetch_all(pool)
    .await?;
    let more = rows.len() > request.page_size.get() as usize;
    rows.truncate(request.page_size.get() as usize);
    let next = more
        .then(|| rows.last())
        .flatten()
        .map(|row| ClientEventCursor {
            occurred_at: ClientEventTime::from_unix_millis(row.occurred_at_unix_ms),
            id: StoredClientEventId::new(row.client_event_id),
        });
    let mut events = Vec::with_capacity(rows.len());
    let mut unreadable = 0_u32;
    for row in rows {
        let stored = (|| {
            let device = row
                .device_id
                .map(|id| {
                    Some(ReportingDevice {
                        id: PairedDeviceId::parse(id).ok()?,
                        label: row
                            .device_label
                            .and_then(|label| ConnectionLabel::parse(label).ok()),
                    })
                })
                .map_or(Some(None), |device| device.map(Some))?;
            Some(StoredClientEvent {
                id: StoredClientEventId::new(row.client_event_id),
                device,
                received_at: ClientEventTime::from_unix_millis(row.received_at_unix_ms),
                event: ClientEvent {
                    key: ClientEventKey::new(row.event_key.cast_unsigned()),
                    occurred_at: ClientEventTime::from_unix_millis(row.occurred_at_unix_ms),
                    page: if row.page_visible {
                        PageVisibility::Visible
                    } else {
                        PageVisibility::Hidden
                    },
                    gateway: row.gateway.map(MachineName::try_new).transpose().ok()?,
                    kind: decode_client_event_fields(
                        &row.kind,
                        &serde_json::from_str(&row.detail).ok()?,
                    )?,
                },
            })
        })();
        match stored {
            Some(stored) => events.push(stored),
            None => unreadable = unreadable.saturating_add(1),
        }
    }
    Ok(ListClientEventsOk {
        events,
        next,
        unreadable,
    })
}
