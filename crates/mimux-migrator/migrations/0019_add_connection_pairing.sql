CREATE TABLE pairing_grant (
    credential_hash BLOB PRIMARY KEY NOT NULL CHECK (length(credential_hash) = 32),
    origin TEXT NOT NULL CHECK (length(origin) BETWEEN 1 AND 256),
    expires_at INTEGER NOT NULL CHECK (expires_at >= 0)
) STRICT;

CREATE TABLE paired_device (
    device_id TEXT PRIMARY KEY NOT NULL CHECK (length(device_id) = 32),
    credential_hash BLOB UNIQUE NOT NULL CHECK (length(credential_hash) = 32),
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 80),
    origin TEXT NOT NULL CHECK (length(origin) BETWEEN 1 AND 256),
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;
