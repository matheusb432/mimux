ALTER TABLE project ADD COLUMN terminal_tab_title TEXT NOT NULL DEFAULT 'icon_session_name'
    CHECK (terminal_tab_title IN ('icon_session_name', 'icon_project_name', 'session_name', 'project_name', 'icon'));
