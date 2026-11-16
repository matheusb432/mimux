-- Mimux no longer drives zellij; a box that selected it starts tmux instead.
CREATE TABLE system_settings_without_zellij (
    system_settings_id INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'shell'
        CHECK (terminal_shell_lifecycle IN ('tmux', 'shell')),
    autostart_enabled INTEGER NOT NULL DEFAULT 0 CHECK (autostart_enabled IN (0, 1)),
    file_icon_theme TEXT NOT NULL DEFAULT 'catppuccin_latte'
        CHECK (file_icon_theme IN ('catppuccin_latte', 'catppuccin_macchiato', 'material')),
    default_terminal_layout_id INTEGER NOT NULL REFERENCES terminal_layout ON DELETE RESTRICT,
    terminal_tab_title_mode TEXT NOT NULL DEFAULT 'name'
        CHECK (terminal_tab_title_mode IN ('name', 'terminal', 'name_and_terminal'))
) STRICT;

INSERT INTO system_settings_without_zellij (
    system_settings_id,
    terminal_shell_lifecycle,
    autostart_enabled,
    file_icon_theme,
    default_terminal_layout_id,
    terminal_tab_title_mode
)
SELECT
    system_settings_id,
    CASE terminal_shell_lifecycle WHEN 'zellij' THEN 'tmux' ELSE terminal_shell_lifecycle END,
    autostart_enabled,
    file_icon_theme,
    default_terminal_layout_id,
    terminal_tab_title_mode
FROM system_settings;

DROP TRIGGER system_settings_prevent_delete;
DROP TRIGGER system_settings_workspace_update;
DROP TABLE system_settings;
ALTER TABLE system_settings_without_zellij RENAME TO system_settings;

CREATE TRIGGER system_settings_prevent_delete BEFORE DELETE ON system_settings
BEGIN SELECT RAISE(ABORT, 'system settings cannot be deleted'); END;

-- The shared settings; the terminal lifecycle and autostart stay with each box.
CREATE TRIGGER system_settings_workspace_update
AFTER UPDATE OF file_icon_theme, terminal_tab_title_mode, default_terminal_layout_id
ON system_settings
BEGIN
    INSERT INTO workspace_touch VALUES ('system_settings', '', 0);
END;
