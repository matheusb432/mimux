CREATE TABLE push_vapid_key (
    push_vapid_key_id INTEGER PRIMARY KEY CHECK (push_vapid_key_id = 1),
    private_key       BLOB NOT NULL CHECK (length(private_key) = 32),
    public_key        BLOB NOT NULL CHECK (length(public_key) = 65)
) STRICT;

CREATE TABLE push_subscription (
    endpoint   TEXT NOT NULL PRIMARY KEY CHECK (length(endpoint) BETWEEN 1 AND 2048),
    app_origin TEXT NOT NULL CHECK (length(app_origin) BETWEEN 1 AND 256),
    p256dh     BLOB NOT NULL CHECK (length(p256dh) = 65),
    auth       BLOB NOT NULL CHECK (length(auth) = 16),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
