ALTER TABLE cmd_palette_action
ADD COLUMN terminal_text_submit INTEGER NOT NULL DEFAULT 0
    CHECK (
        terminal_text_submit IN (0, 1)
        AND (
            terminal_text_submit = 0
            OR cmd_palette_action_kind = 'text'
        )
    );
