//! Keeps what a browser page reported, then drops events past the retention bounds.

use mimux_models::connections::{
    PairedDeviceId,
    client_event::{
        CLIENT_EVENT_RETENTION, CLIENT_EVENTS_STORED_MAX, ClientEventReport, ClientEventTime,
        PageVisibility,
    },
};
use mimux_wire::client_event_fields::encode_client_event_fields;

pub struct RecordClientEvents {
    /// The paired device whose credential the report carried.
    pub device: Option<PairedDeviceId>,
    pub report: ClientEventReport,
    pub received_at: ClientEventTime,
}

#[derive(Debug, thiserror::Error)]
pub enum RecordClientEventsError {
    #[error("client event storage is unavailable")]
    Database(#[from] sqlx::Error),
}

/// Records each event of the report that this device did not report before, returning how many
/// were new.
#[cqrsy::command]
pub async fn execute(
    request: RecordClientEvents,
    pool: &sqlx::SqlitePool,
) -> Result<u64, RecordClientEventsError> {
    let device_id = request.device.as_ref().map(PairedDeviceId::as_str);
    let received_at = request.received_at.unix_millis();
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut recorded = 0;
    for event in request.report.events() {
        let event_key = event.key.get().cast_signed();
        let occurred_at = event.occurred_at.unix_millis();
        let page_visible = event.page == PageVisibility::Visible;
        let gateway = event.gateway.as_ref().map(ToString::to_string);
        let kind = event.kind.name();
        let detail = encode_client_event_fields(&event.kind).to_string();
        recorded += sqlx::query!(
            "INSERT INTO client_event \
             (device_id, event_key, occurred_at_unix_ms, received_at_unix_ms, page_visible, \
              gateway, kind, detail) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT DO NOTHING",
            device_id,
            event_key,
            occurred_at,
            received_at,
            page_visible,
            gateway,
            kind,
            detail,
        )
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    }
    let kept_since = request
        .received_at
        .saturating_sub(CLIENT_EVENT_RETENTION)
        .unix_millis();
    sqlx::query!(
        "DELETE FROM client_event WHERE received_at_unix_ms < ?1",
        kept_since
    )
    .execute(&mut *transaction)
    .await?;
    let kept_max = i64::from(CLIENT_EVENTS_STORED_MAX);
    sqlx::query!(
        "DELETE FROM client_event WHERE client_event_id <= ( \
             SELECT client_event_id FROM client_event \
             ORDER BY client_event_id DESC LIMIT 1 OFFSET ?1 \
         )",
        kept_max
    )
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(recorded)
}
