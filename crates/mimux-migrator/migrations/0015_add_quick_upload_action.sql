CREATE TABLE cmd_palette_menu_entry_new (
    cmd_palette_menu_entry_id INTEGER PRIMARY KEY,
    profile_id                INTEGER NOT NULL,
    cmd_palette_menu_id       INTEGER NOT NULL,
    position                  INTEGER NOT NULL CHECK (position >= 0),
    cmd_palette_action_id     INTEGER
        REFERENCES "cmd_palette_action" (cmd_palette_action_id) ON DELETE RESTRICT,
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
                'cycle_theme',
                'quick_upload'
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

INSERT INTO cmd_palette_menu_entry_new (cmd_palette_menu_entry_id, profile_id, cmd_palette_menu_id, position, cmd_palette_action_id, built_in_action, child_cmd_palette_menu_id)
SELECT cmd_palette_menu_entry_id, profile_id, cmd_palette_menu_id, position, cmd_palette_action_id, built_in_action, child_cmd_palette_menu_id FROM cmd_palette_menu_entry;

DROP TABLE cmd_palette_menu_entry;

ALTER TABLE cmd_palette_menu_entry_new RENAME TO cmd_palette_menu_entry;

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

CREATE TABLE profile_keybar_action_new (
    profile_keybar_action_id INTEGER PRIMARY KEY,
    profile_id               INTEGER NOT NULL
        REFERENCES profile (profile_id) ON DELETE CASCADE,
    position                 INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
    cmd_palette_action_id    INTEGER
        REFERENCES "cmd_palette_action" (cmd_palette_action_id) ON DELETE RESTRICT,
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
                'cycle_theme',
                'quick_upload'
            )
        ),
    CHECK (
        (cmd_palette_action_id IS NOT NULL)
        + (built_in_action IS NOT NULL)
        = 1
    ),
    UNIQUE (profile_id, position)
) STRICT;

INSERT INTO profile_keybar_action_new (profile_keybar_action_id, profile_id, position, cmd_palette_action_id, built_in_action)
SELECT profile_keybar_action_id, profile_id, position, cmd_palette_action_id, built_in_action FROM profile_keybar_action;

DROP TABLE profile_keybar_action;

ALTER TABLE profile_keybar_action_new RENAME TO profile_keybar_action;

CREATE UNIQUE INDEX profile_keybar_action_built_in_unique
ON profile_keybar_action (profile_id, built_in_action)
WHERE built_in_action IS NOT NULL;

CREATE INDEX profile_keybar_action_custom
ON profile_keybar_action (cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE UNIQUE INDEX profile_keybar_action_custom_unique
ON profile_keybar_action (profile_id, cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;
