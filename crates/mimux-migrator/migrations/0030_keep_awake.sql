ALTER TABLE system_settings ADD COLUMN keep_awake TEXT NOT NULL DEFAULT 'agents_and_terminals'
CHECK (keep_awake IN ('agents_and_terminals', 'terminals', 'off'));

ALTER TABLE system_settings ADD COLUMN keep_awake_on_battery TEXT NOT NULL DEFAULT 'terminals'
CHECK (keep_awake_on_battery IN ('agents_and_terminals', 'terminals', 'off'));
