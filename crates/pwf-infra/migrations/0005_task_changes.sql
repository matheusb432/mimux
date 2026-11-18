CREATE TABLE task_changes (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id      TEXT NOT NULL CHECK (length(task_id) BETWEEN 1 AND 64),
    kind         TEXT NOT NULL CHECK (kind IN ('created', 'updated', 'deleted')),
    status       TEXT CHECK (status IN ('active', 'backlog', 'done', 'cancelled')),
    revision     TEXT CHECK (
        length(revision) = 64
        AND revision NOT GLOB '*[^0-9a-f]*'
    ),
    origin       TEXT NOT NULL CHECK (origin IN ('request', 'file')),
    box_name     TEXT CHECK (length(box_name) BETWEEN 1 AND 64),
    request_id   TEXT CHECK (length(request_id) BETWEEN 1 AND 64),
    recorded_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK (kind <> 'deleted' OR revision IS NULL),
    CHECK (origin = 'request' OR (box_name IS NULL AND request_id IS NULL))
) STRICT;

CREATE INDEX task_changes_by_task ON task_changes (task_id, seq);
CREATE INDEX task_changes_by_recorded_at ON task_changes (recorded_at);

CREATE TABLE task_requests (
    request_id   TEXT PRIMARY KEY CHECK (length(request_id) BETWEEN 1 AND 64),
    fingerprint  TEXT NOT NULL CHECK (
        length(fingerprint) = 64
        AND fingerprint NOT GLOB '*[^0-9a-f]*'
    ),
    task_id      TEXT NOT NULL CHECK (length(task_id) BETWEEN 1 AND 64),
    task_title   TEXT NOT NULL,
    task_status  TEXT NOT NULL CHECK (task_status IN ('active', 'backlog', 'done', 'cancelled')),
    recorded_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE INDEX task_requests_by_recorded_at ON task_requests (recorded_at);
