CREATE TABLE system_settings (
    system_settings_id      INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'tmux'
        CHECK (terminal_shell_lifecycle IN ('tmux', 'shell'))
) STRICT;

INSERT INTO system_settings (system_settings_id, terminal_shell_lifecycle)
VALUES (1, 'tmux');
