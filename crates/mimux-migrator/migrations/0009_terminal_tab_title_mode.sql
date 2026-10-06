ALTER TABLE system_settings ADD COLUMN terminal_tab_title_mode TEXT NOT NULL DEFAULT 'name'
    CHECK (terminal_tab_title_mode IN ('name', 'terminal', 'name_and_terminal'));
