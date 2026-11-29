-- What paired browsers report about their pages, stream connections, and failures, which this box
-- keeps for diagnosis; the server prunes it by age and count as reports arrive.
CREATE TABLE client_event (
    client_event_id INTEGER PRIMARY KEY,
    -- NULL for a report no paired device made, such as one over the local socket.
    device_id TEXT,
    -- The browser's random identifier for the event, so a repeated report records it once.
    event_key INTEGER NOT NULL,
    -- Unix milliseconds by the device's clock.
    occurred_at_unix_ms INTEGER NOT NULL,
    -- Unix milliseconds by this box's clock.
    received_at_unix_ms INTEGER NOT NULL,
    page_visible INTEGER NOT NULL CHECK (page_visible IN (0, 1)),
    -- The box the event concerns, by its `[remote] name`.
    gateway TEXT,
    -- Readers skip kinds they do not know, so a new kind needs no migration.
    kind TEXT NOT NULL,
    -- The kind's own fields.
    detail TEXT NOT NULL CHECK (JSON_VALID(detail))
);

CREATE UNIQUE INDEX client_event_device_event_key
ON client_event (IFNULL(device_id, ''), event_key);

CREATE INDEX client_event_occurred_at
ON client_event (occurred_at_unix_ms, client_event_id);

CREATE INDEX client_event_received_at
ON client_event (received_at_unix_ms);
