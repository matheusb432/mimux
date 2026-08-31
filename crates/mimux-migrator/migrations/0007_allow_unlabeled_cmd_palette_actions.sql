CREATE TABLE cmd_palette_action_next (
    cmd_palette_action_id   INTEGER PRIMARY KEY,
    cmd_palette_action_kind TEXT NOT NULL
        REFERENCES cmd_palette_action_kind (cmd_palette_action_kind),
    display_name            TEXT UNIQUE
        CHECK (
            display_name IS NULL
            OR (
                length(CAST(display_name AS BLOB)) BETWEEN 1 AND 64
                AND display_name = trim(display_name)
            )
        ),
    icon_id                 TEXT NOT NULL
        CHECK (
            length(icon_id) BETWEEN 1 AND 64
            AND icon_id = lower(icon_id)
            AND icon_id NOT GLOB '*[^a-z0-9-]*'
            AND icon_id NOT LIKE '-%'
            AND icon_id NOT LIKE '%-'
            AND icon_id NOT LIKE '%--%'
        ),
    keypress_key            TEXT
        CHECK (
            keypress_key IS NULL
            OR (
                length(keypress_key) = 1
                AND unicode(keypress_key) BETWEEN 32 AND 126
            )
            OR keypress_key IN (
                'enter',
                'escape',
                'tab',
                'backspace',
                'arrow_up',
                'arrow_down',
                'arrow_left',
                'arrow_right',
                'home',
                'end'
            )
        ),
    keypress_modifier       TEXT
        CHECK (keypress_modifier IS NULL OR keypress_modifier IN ('control', 'alt')),
    terminal_text           TEXT
        CHECK (
            terminal_text IS NULL
            OR length(CAST(terminal_text AS BLOB)) BETWEEN 1 AND 512
        ),
    terminal_text_submit    INTEGER NOT NULL DEFAULT 0
        CHECK (
            terminal_text_submit IN (0, 1)
            AND (
                terminal_text_submit = 0
                OR cmd_palette_action_kind = 'text'
            )
        ),
    CHECK (
        (cmd_palette_action_kind = 'keypress'
            AND keypress_key IS NOT NULL
            AND terminal_text IS NULL)
        OR
        (cmd_palette_action_kind = 'text'
            AND keypress_key IS NULL
            AND keypress_modifier IS NULL
            AND terminal_text IS NOT NULL)
    ),
    CHECK (
        keypress_modifier IS NULL
        OR (
            length(keypress_key) = 1
            AND unicode(keypress_key) BETWEEN 32 AND 126
        )
    ),
    CHECK (
        keypress_modifier IS NULL
        OR keypress_modifier <> 'control'
        OR keypress_key GLOB '[A-Za-z]'
    )
) STRICT;

INSERT INTO cmd_palette_action_next (
    cmd_palette_action_id,
    cmd_palette_action_kind,
    display_name,
    icon_id,
    keypress_key,
    keypress_modifier,
    terminal_text,
    terminal_text_submit
)
SELECT
    cmd_palette_action_id,
    cmd_palette_action_kind,
    display_name,
    icon_id,
    keypress_key,
    keypress_modifier,
    terminal_text,
    terminal_text_submit
FROM cmd_palette_action;

CREATE TABLE cmd_palette_menu_entry_next (
    cmd_palette_menu_entry_id INTEGER PRIMARY KEY,
    profile_id                INTEGER NOT NULL,
    cmd_palette_menu_id       INTEGER NOT NULL,
    position                  INTEGER NOT NULL CHECK (position >= 0),
    cmd_palette_action_id     INTEGER
        REFERENCES cmd_palette_action_next (cmd_palette_action_id) ON DELETE RESTRICT,
    built_in_action           TEXT
        CHECK (
            built_in_action IS NULL
            OR built_in_action IN (
                'escape',
                'tab',
                'control',
                'alt',
                'interrupt',
                'backspace',
                'left',
                'up',
                'down',
                'right',
                'home',
                'end',
                'open_terminal_picker',
                'create_project_session',
                'paste_clipboard',
                'begin_selection',
                'open_settings',
                'cycle_theme'
            )
        ),
    child_cmd_palette_menu_id INTEGER,
    FOREIGN KEY (profile_id, cmd_palette_menu_id)
        REFERENCES cmd_palette_menu (profile_id, cmd_palette_menu_id)
        ON DELETE CASCADE,
    FOREIGN KEY (profile_id, child_cmd_palette_menu_id)
        REFERENCES cmd_palette_menu (profile_id, cmd_palette_menu_id)
        ON DELETE RESTRICT,
    CHECK (
        (cmd_palette_action_id IS NOT NULL)
        + (built_in_action IS NOT NULL)
        + (child_cmd_palette_menu_id IS NOT NULL)
        = 1
    ),
    CHECK (
        child_cmd_palette_menu_id IS NULL
        OR child_cmd_palette_menu_id <> cmd_palette_menu_id
    ),
    UNIQUE (cmd_palette_menu_id, position)
) STRICT;

INSERT INTO cmd_palette_menu_entry_next (
    cmd_palette_menu_entry_id,
    profile_id,
    cmd_palette_menu_id,
    position,
    cmd_palette_action_id,
    built_in_action,
    child_cmd_palette_menu_id
)
SELECT
    cmd_palette_menu_entry_id,
    profile_id,
    cmd_palette_menu_id,
    position,
    cmd_palette_action_id,
    built_in_action,
    child_cmd_palette_menu_id
FROM cmd_palette_menu_entry;

CREATE TABLE profile_keybar_action_next (
    profile_keybar_action_id INTEGER PRIMARY KEY,
    profile_id               INTEGER NOT NULL
        REFERENCES profile (profile_id) ON DELETE CASCADE,
    position                 INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
    cmd_palette_action_id    INTEGER
        REFERENCES cmd_palette_action_next (cmd_palette_action_id) ON DELETE RESTRICT,
    built_in_action          TEXT
        CHECK (
            built_in_action IS NULL
            OR built_in_action IN (
                'escape',
                'tab',
                'control',
                'alt',
                'interrupt',
                'backspace',
                'left',
                'up',
                'down',
                'right',
                'home',
                'end',
                'open_terminal_picker',
                'create_project_session',
                'paste_clipboard',
                'begin_selection',
                'open_settings',
                'cycle_theme'
            )
        ),
    CHECK (
        (cmd_palette_action_id IS NOT NULL)
        + (built_in_action IS NOT NULL)
        = 1
    ),
    UNIQUE (profile_id, position)
) STRICT;

INSERT INTO profile_keybar_action_next (
    profile_keybar_action_id,
    profile_id,
    position,
    cmd_palette_action_id,
    built_in_action
)
SELECT
    profile_keybar_action_id,
    profile_id,
    position,
    cmd_palette_action_id,
    built_in_action
FROM profile_keybar_action;

CREATE TEMP TABLE mimux_0007_row_count_check (
    difference INTEGER NOT NULL CHECK (difference = 0)
);

INSERT INTO mimux_0007_row_count_check (difference)
VALUES
    ((SELECT COUNT(*) FROM cmd_palette_action)
        - (SELECT COUNT(*) FROM cmd_palette_action_next)),
    ((SELECT COUNT(*) FROM cmd_palette_menu_entry)
        - (SELECT COUNT(*) FROM cmd_palette_menu_entry_next)),
    ((SELECT COUNT(*) FROM profile_keybar_action)
        - (SELECT COUNT(*) FROM profile_keybar_action_next));

DROP TABLE mimux_0007_row_count_check;
DROP TABLE cmd_palette_menu_entry;
DROP TABLE profile_keybar_action;
DROP TABLE cmd_palette_action;

ALTER TABLE cmd_palette_action_next RENAME TO cmd_palette_action;
ALTER TABLE cmd_palette_menu_entry_next RENAME TO cmd_palette_menu_entry;
ALTER TABLE profile_keybar_action_next RENAME TO profile_keybar_action;

CREATE TRIGGER cmd_palette_action_display_name_control_insert
BEFORE INSERT ON cmd_palette_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER cmd_palette_action_display_name_control_update
BEFORE UPDATE OF display_name ON cmd_palette_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER cmd_palette_action_terminal_text_control_insert
BEFORE INSERT ON cmd_palette_action
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action text contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.terminal_text)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.terminal_text, position, 1)) < 32
            OR unicode(substr(NEW.terminal_text, position, 1)) = 127
            OR unicode(substr(NEW.terminal_text, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER cmd_palette_action_terminal_text_control_update
BEFORE UPDATE OF terminal_text ON cmd_palette_action
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action text contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.terminal_text)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.terminal_text, position, 1)) < 32
            OR unicode(substr(NEW.terminal_text, position, 1)) = 127
            OR unicode(substr(NEW.terminal_text, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER cmd_palette_menu_entry_cycle_insert
BEFORE INSERT ON cmd_palette_menu_entry
WHEN NEW.child_cmd_palette_menu_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette menu cycle')
    WHERE EXISTS (
        WITH RECURSIVE descendant(cmd_palette_menu_id) AS (
            SELECT NEW.child_cmd_palette_menu_id
            UNION
            SELECT cmd_palette_menu_entry.child_cmd_palette_menu_id
            FROM cmd_palette_menu_entry
            JOIN descendant
              ON descendant.cmd_palette_menu_id = cmd_palette_menu_entry.cmd_palette_menu_id
            WHERE cmd_palette_menu_entry.child_cmd_palette_menu_id IS NOT NULL
        )
        SELECT 1
        FROM descendant
        WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
    );
END;

CREATE TRIGGER cmd_palette_menu_entry_cycle_update
BEFORE UPDATE OF profile_id, cmd_palette_menu_id, child_cmd_palette_menu_id ON cmd_palette_menu_entry
WHEN NEW.child_cmd_palette_menu_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette menu cycle')
    WHERE EXISTS (
        WITH RECURSIVE descendant(cmd_palette_menu_id) AS (
            SELECT NEW.child_cmd_palette_menu_id
            UNION
            SELECT cmd_palette_menu_entry.child_cmd_palette_menu_id
            FROM cmd_palette_menu_entry
            JOIN descendant
              ON descendant.cmd_palette_menu_id = cmd_palette_menu_entry.cmd_palette_menu_id
            WHERE
                cmd_palette_menu_entry.child_cmd_palette_menu_id IS NOT NULL
                AND cmd_palette_menu_entry.cmd_palette_menu_entry_id <> OLD.cmd_palette_menu_entry_id
        )
        SELECT 1
        FROM descendant
        WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
    );
END;

CREATE INDEX cmd_palette_action_display_name_nocase
ON cmd_palette_action (display_name COLLATE NOCASE, cmd_palette_action_id);

CREATE INDEX cmd_palette_menu_entry_action
ON cmd_palette_menu_entry (cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_action_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_built_in_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, built_in_action)
WHERE built_in_action IS NOT NULL;

CREATE INDEX cmd_palette_menu_entry_child
ON cmd_palette_menu_entry (child_cmd_palette_menu_id)
WHERE child_cmd_palette_menu_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_child_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, child_cmd_palette_menu_id)
WHERE child_cmd_palette_menu_id IS NOT NULL;

CREATE INDEX cmd_palette_menu_entry_profile_order
ON cmd_palette_menu_entry (profile_id, cmd_palette_menu_id, position);

CREATE UNIQUE INDEX profile_keybar_action_built_in_unique
ON profile_keybar_action (profile_id, built_in_action)
WHERE built_in_action IS NOT NULL;

CREATE INDEX profile_keybar_action_custom
ON profile_keybar_action (cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE UNIQUE INDEX profile_keybar_action_custom_unique
ON profile_keybar_action (profile_id, cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE TEMP TABLE mimux_0007_foreign_key_check (
    violation_count INTEGER NOT NULL CHECK (violation_count = 0)
);

INSERT INTO mimux_0007_foreign_key_check (violation_count)
SELECT COUNT(*) FROM pragma_foreign_key_check;

DROP TABLE mimux_0007_foreign_key_check;
