ALTER TABLE profile ADD COLUMN terminal_layout_id INTEGER
    REFERENCES terminal_layout(terminal_layout_id) ON DELETE SET NULL;
