CREATE TABLE system_settings_zellij (
    system_settings_id INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'shell'
        CHECK (terminal_shell_lifecycle IN ('tmux', 'zellij', 'shell')),
    autostart_enabled INTEGER NOT NULL DEFAULT 0 CHECK (autostart_enabled IN (0, 1)),
    file_icon_theme TEXT NOT NULL DEFAULT 'catppuccin_latte'
        CHECK (file_icon_theme IN ('catppuccin_latte', 'catppuccin_macchiato', 'material')),
    default_terminal_layout_id INTEGER NOT NULL REFERENCES terminal_layout ON DELETE RESTRICT
) STRICT;

INSERT INTO system_settings_zellij (
    system_settings_id,
    terminal_shell_lifecycle,
    autostart_enabled,
    file_icon_theme,
    default_terminal_layout_id
)
SELECT
    system_settings_id,
    terminal_shell_lifecycle,
    autostart_enabled,
    file_icon_theme,
    default_terminal_layout_id
FROM system_settings;

DROP TRIGGER system_settings_prevent_delete;
DROP TABLE system_settings;
ALTER TABLE system_settings_zellij RENAME TO system_settings;

CREATE TRIGGER system_settings_prevent_delete BEFORE DELETE ON system_settings
BEGIN SELECT RAISE(ABORT, 'system settings cannot be deleted'); END;
