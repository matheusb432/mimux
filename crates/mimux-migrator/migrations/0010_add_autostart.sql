CREATE TABLE IF NOT EXISTS _mimux_migration_context (
    migration_context_id                       INTEGER PRIMARY KEY
        CHECK (migration_context_id = 1),
    preserve_existing_terminal_shell_lifecycle INTEGER NOT NULL
        CHECK (preserve_existing_terminal_shell_lifecycle IN (0, 1))
) STRICT;

INSERT INTO _mimux_migration_context (
    migration_context_id,
    preserve_existing_terminal_shell_lifecycle
)
VALUES (1, 0)
ON CONFLICT (migration_context_id) DO NOTHING;

DROP TRIGGER system_settings_prevent_delete;

CREATE TABLE system_settings_next (
    system_settings_id       INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'shell'
        CHECK (terminal_shell_lifecycle IN ('tmux', 'shell')),
    autostart_enabled        INTEGER NOT NULL DEFAULT 0
        CHECK (autostart_enabled IN (0, 1))
) STRICT;

INSERT INTO system_settings_next (
    system_settings_id,
    terminal_shell_lifecycle,
    autostart_enabled
)
SELECT
    system_settings_id,
    CASE preserve_existing_terminal_shell_lifecycle
        WHEN 1 THEN terminal_shell_lifecycle
        ELSE 'shell'
    END,
    0
FROM system_settings
CROSS JOIN _mimux_migration_context;

DROP TABLE system_settings;
ALTER TABLE system_settings_next RENAME TO system_settings;

CREATE TRIGGER system_settings_prevent_delete
BEFORE DELETE ON system_settings
BEGIN
    SELECT RAISE(ABORT, 'system settings row cannot be deleted');
END;

DROP TABLE _mimux_migration_context;
