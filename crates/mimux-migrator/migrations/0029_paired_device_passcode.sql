-- A paired device's passcode, which every box of the workspace enforces. Clearing a passcode keeps
-- its row without secrets, so a box can tell a passcode cleared at `changed_at` from one it never
-- received.
CREATE TABLE paired_device_passcode (
    device_id TEXT PRIMARY KEY NOT NULL
    REFERENCES paired_device(device_id) ON DELETE CASCADE,
    -- Argon2id's salt and output for the passcode.
    passcode_salt BLOB CHECK (passcode_salt IS NULL OR LENGTH(passcode_salt) = 16),
    passcode_hash BLOB CHECK (passcode_hash IS NULL OR LENGTH(passcode_hash) = 32),
    -- The key that signs the device's unlock tokens, made when its passcode was set.
    unlock_key BLOB CHECK (unlock_key IS NULL OR LENGTH(unlock_key) = 32),
    -- Unix seconds of the latest set or clear.
    changed_at INTEGER NOT NULL CHECK (changed_at >= 0),
    CHECK (
        (passcode_salt IS NULL) = (passcode_hash IS NULL)
        AND (passcode_salt IS NULL) = (unlock_key IS NULL)
    )
) STRICT;

CREATE TRIGGER paired_device_passcode_replica_delete AFTER DELETE ON paired_device_passcode
BEGIN
    INSERT INTO replica_touch VALUES ('core.paired_device_passcode', old.device_id, 1);
END;

CREATE TRIGGER paired_device_passcode_replica_insert AFTER INSERT ON paired_device_passcode
BEGIN
    INSERT INTO replica_touch VALUES ('core.paired_device_passcode', new.device_id, 0);
END;

CREATE TRIGGER paired_device_passcode_replica_update AFTER UPDATE ON paired_device_passcode
BEGIN
    INSERT INTO replica_touch (kind, key, deleted)
    SELECT
        'core.paired_device_passcode' AS kind,
        old.device_id AS key,
        1 AS deleted
    WHERE old.device_id IS NOT new.device_id;
    INSERT INTO replica_touch (kind, key, deleted)
    VALUES ('core.paired_device_passcode', new.device_id, 0);
END;

-- A pairing code issued with a passcode keeps the passcode's secrets for the device it pairs.
ALTER TABLE pairing_grant ADD COLUMN passcode_salt BLOB
CHECK (passcode_salt IS NULL OR LENGTH(passcode_salt) = 16);
ALTER TABLE pairing_grant ADD COLUMN passcode_hash BLOB
CHECK (passcode_hash IS NULL OR LENGTH(passcode_hash) = 32);
ALTER TABLE pairing_grant ADD COLUMN unlock_key BLOB
CHECK (
    (unlock_key IS NULL OR LENGTH(unlock_key) = 32)
    AND (passcode_salt IS NULL) = (passcode_hash IS NULL)
    AND (passcode_salt IS NULL) = (unlock_key IS NULL)
);
