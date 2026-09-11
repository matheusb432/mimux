ALTER TABLE pairing_grant ADD COLUMN paired_device_id TEXT
    CHECK (paired_device_id IS NULL OR length(paired_device_id) = 32);
ALTER TABLE pairing_grant ADD COLUMN paired_device_label TEXT
    CHECK (
        (paired_device_id IS NULL AND paired_device_label IS NULL)
        OR (paired_device_id IS NOT NULL AND paired_device_label IS NOT NULL
            AND length(paired_device_label) BETWEEN 1 AND 80)
    );
