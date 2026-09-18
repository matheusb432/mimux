CREATE TABLE cmd_palette_menu_next (
    cmd_palette_menu_id INTEGER PRIMARY KEY,
    root_cmd_palette_menu_id INTEGER NOT NULL
        REFERENCES cmd_palette_menu_next (cmd_palette_menu_id) DEFERRABLE INITIALLY DEFERRED,
    display_name        TEXT NOT NULL
        CHECK (
            length(CAST(display_name AS BLOB)) BETWEEN 1 AND 64
            AND display_name = trim(display_name)
        ),
    icon_id             TEXT NOT NULL
        CHECK (
            length(icon_id) BETWEEN 1 AND 64
            AND icon_id = lower(icon_id)
            AND icon_id NOT GLOB '*[^a-z0-9-]*'
            AND icon_id NOT LIKE '-%'
            AND icon_id NOT LIKE '%-'
            AND icon_id NOT LIKE '%--%'
        ),
    UNIQUE (root_cmd_palette_menu_id, cmd_palette_menu_id),
    UNIQUE (root_cmd_palette_menu_id, display_name)
) STRICT;

CREATE TABLE cmd_palette_menu_entry_next (
    cmd_palette_menu_entry_id INTEGER PRIMARY KEY,
    root_cmd_palette_menu_id                INTEGER NOT NULL,
    cmd_palette_menu_id       INTEGER NOT NULL,
    position                  INTEGER NOT NULL CHECK (position >= 0),
    terminal_action_id     INTEGER
        REFERENCES "terminal_action" (terminal_action_id) ON DELETE RESTRICT,
    child_cmd_palette_menu_id INTEGER,
    FOREIGN KEY (root_cmd_palette_menu_id, cmd_palette_menu_id)
        REFERENCES cmd_palette_menu_next (root_cmd_palette_menu_id, cmd_palette_menu_id)
        ON DELETE CASCADE,
    FOREIGN KEY (root_cmd_palette_menu_id, child_cmd_palette_menu_id)
        REFERENCES cmd_palette_menu_next (root_cmd_palette_menu_id, cmd_palette_menu_id)
        ON DELETE RESTRICT,
    CHECK (
        (terminal_action_id IS NOT NULL)
        + (child_cmd_palette_menu_id IS NOT NULL)
        = 1
    ),
    CHECK (
        child_cmd_palette_menu_id IS NULL
        OR child_cmd_palette_menu_id <> cmd_palette_menu_id
    ),
    UNIQUE (cmd_palette_menu_id, position)
) STRICT;

CREATE TABLE terminal_keybar (
    terminal_keybar_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 64 AND title = trim(title))
) STRICT;

CREATE TABLE terminal_keybar_action (
    terminal_keybar_action_id INTEGER PRIMARY KEY,
    terminal_keybar_id INTEGER NOT NULL REFERENCES terminal_keybar ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
    terminal_action_id INTEGER NOT NULL REFERENCES terminal_action ON DELETE RESTRICT,
    UNIQUE (terminal_keybar_id, position),
    UNIQUE (terminal_keybar_id, terminal_action_id)
) STRICT;

INSERT INTO cmd_palette_menu_next (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id)
SELECT menu.cmd_palette_menu_id, palette.cmd_palette_menu_id, menu.display_name, menu.icon_id
FROM cmd_palette_menu AS menu JOIN profile_cmd_palette AS palette USING (profile_id);

INSERT INTO cmd_palette_menu_entry_next (
    cmd_palette_menu_entry_id, root_cmd_palette_menu_id, cmd_palette_menu_id,
    position, terminal_action_id, child_cmd_palette_menu_id
)
SELECT entry.cmd_palette_menu_entry_id, palette.cmd_palette_menu_id, entry.cmd_palette_menu_id,
       entry.position, entry.terminal_action_id, entry.child_cmd_palette_menu_id
FROM cmd_palette_menu_entry AS entry JOIN profile_cmd_palette AS palette USING (profile_id);

INSERT INTO terminal_keybar (terminal_keybar_id, title) SELECT profile_id, name FROM profile;
INSERT INTO terminal_keybar_action (terminal_keybar_action_id, terminal_keybar_id, position, terminal_action_id)
SELECT profile_keybar_action_id, profile_id, position, terminal_action_id FROM profile_keybar_action;

CREATE TEMP TABLE terminal_layout_seed AS
SELECT profile.profile_id, CASE profile.name WHEN 'fun' THEN 'personal' ELSE profile.name END AS title, profile.appearance_icon AS icon_id,
       profile.appearance_color AS color, palette.cmd_palette_menu_id
FROM profile JOIN profile_cmd_palette AS palette USING (profile_id);

DROP TABLE profile_cmd_palette;
DROP TABLE cmd_palette_menu_entry;
DROP TABLE cmd_palette_menu;
DROP TABLE profile_keybar_action;
ALTER TABLE cmd_palette_menu_next RENAME TO cmd_palette_menu;
ALTER TABLE cmd_palette_menu_entry_next RENAME TO cmd_palette_menu_entry;

CREATE TABLE terminal_layout (
    terminal_layout_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL COLLATE NOCASE UNIQUE
        CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 64 AND title = trim(title)),
    icon_id TEXT NOT NULL CHECK (
        length(icon_id) BETWEEN 1 AND 64 AND icon_id = lower(icon_id)
        AND icon_id NOT GLOB '*[^a-z0-9-]*' AND icon_id NOT LIKE '-%'
        AND icon_id NOT LIKE '%-' AND icon_id NOT LIKE '%--%'
    ),
    color TEXT NOT NULL CHECK (
        length(color) = 7 AND substr(color, 1, 1) = '#'
        AND substr(color, 2) NOT GLOB '*[^0-9a-f]*'
    ),
    cmd_palette_menu_id INTEGER NOT NULL REFERENCES cmd_palette_menu ON DELETE RESTRICT,
    terminal_keybar_id INTEGER NOT NULL REFERENCES terminal_keybar ON DELETE RESTRICT
) STRICT;

INSERT INTO terminal_layout (terminal_layout_id, title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id)
SELECT profile_id, title, icon_id, color, cmd_palette_menu_id, profile_id FROM terminal_layout_seed;

INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id)
SELECT 1, 1, 'Main', 'circle-dot' WHERE NOT EXISTS (SELECT 1 FROM terminal_layout);
INSERT INTO terminal_keybar (terminal_keybar_id, title)
SELECT COALESCE(MAX(terminal_keybar_id), 0) + 1, 'personal' FROM terminal_keybar HAVING NOT EXISTS (SELECT 1 FROM terminal_layout);
INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id)
SELECT 1, 1, defaults.position, action.terminal_action_id
FROM (
    SELECT 0 AS position, 'open_terminal_picker' AS built_in_action
    UNION ALL SELECT 1, 'paste_clipboard'
    UNION ALL SELECT 2, 'begin_selection'
    UNION ALL SELECT 3, 'open_settings'
    UNION ALL SELECT 4, 'cycle_theme'
) AS defaults JOIN terminal_action_built_in AS action USING (built_in_action)
WHERE NOT EXISTS (SELECT 1 FROM terminal_layout);
INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id)
SELECT (SELECT MAX(terminal_keybar_id) FROM terminal_keybar), defaults.position, action.terminal_action_id
FROM (
    SELECT 0 AS position, 'escape' AS built_in_action
    UNION ALL SELECT 1, 'tab' UNION ALL SELECT 2, 'control' UNION ALL SELECT 3, 'alt'
    UNION ALL SELECT 4, 'interrupt' UNION ALL SELECT 5, 'backspace'
    UNION ALL SELECT 6, 'left' UNION ALL SELECT 7, 'up' UNION ALL SELECT 8, 'down'
    UNION ALL SELECT 9, 'right' UNION ALL SELECT 10, 'home' UNION ALL SELECT 11, 'end'
) AS defaults JOIN terminal_action_built_in AS action USING (built_in_action)
WHERE NOT EXISTS (SELECT 1 FROM terminal_layout);
INSERT INTO terminal_layout (terminal_layout_id, title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id)
SELECT 1, 'personal', 'terminal', '#f47700', 1, (SELECT MAX(terminal_keybar_id) FROM terminal_keybar) WHERE NOT EXISTS (SELECT 1 FROM terminal_layout);

CREATE TABLE system_settings_next (
    system_settings_id INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'shell' CHECK (terminal_shell_lifecycle IN ('tmux', 'shell')),
    autostart_enabled INTEGER NOT NULL DEFAULT 0 CHECK (autostart_enabled IN (0, 1)),
    file_icon_theme TEXT NOT NULL DEFAULT 'catppuccin_latte'
        CHECK (file_icon_theme IN ('catppuccin_latte', 'catppuccin_macchiato', 'material')),
    default_terminal_layout_id INTEGER NOT NULL REFERENCES terminal_layout ON DELETE RESTRICT
) STRICT;
INSERT INTO system_settings_next
SELECT system_settings_id, terminal_shell_lifecycle, autostart_enabled, file_icon_theme,
    (SELECT terminal_layout_id FROM terminal_layout ORDER BY title = 'personal' COLLATE NOCASE DESC, terminal_layout_id LIMIT 1)
FROM system_settings;
DROP TABLE system_settings;
ALTER TABLE system_settings_next RENAME TO system_settings;
CREATE TRIGGER system_settings_prevent_delete BEFORE DELETE ON system_settings
BEGIN SELECT RAISE(ABORT, 'system settings cannot be deleted'); END;

ALTER TABLE project ADD COLUMN terminal_layout_id INTEGER REFERENCES terminal_layout ON DELETE SET NULL;
UPDATE terminal_keybar SET title = (SELECT title FROM terminal_layout_seed WHERE profile_id = terminal_keybar_id)
WHERE terminal_keybar_id IN (SELECT profile_id FROM terminal_layout_seed);
UPDATE cmd_palette_menu SET display_name = (SELECT title FROM terminal_layout_seed WHERE terminal_layout_seed.cmd_palette_menu_id = cmd_palette_menu.cmd_palette_menu_id)
WHERE cmd_palette_menu_id IN (SELECT cmd_palette_menu_id FROM terminal_layout_seed)
  AND NOT EXISTS (
    SELECT 1 FROM cmd_palette_menu AS child JOIN terminal_layout_seed AS seed ON seed.cmd_palette_menu_id = cmd_palette_menu.cmd_palette_menu_id
    WHERE child.root_cmd_palette_menu_id = cmd_palette_menu.cmd_palette_menu_id
      AND child.cmd_palette_menu_id <> cmd_palette_menu.cmd_palette_menu_id AND child.display_name = seed.title
  );
DROP TABLE terminal_layout_seed;

CREATE INDEX terminal_keybar_action_action ON terminal_keybar_action (terminal_action_id);
CREATE INDEX cmd_palette_menu_entry_action ON cmd_palette_menu_entry (terminal_action_id);
CREATE UNIQUE INDEX cmd_palette_menu_entry_action_unique ON cmd_palette_menu_entry (cmd_palette_menu_id, terminal_action_id);
CREATE UNIQUE INDEX cmd_palette_menu_entry_child_unique ON cmd_palette_menu_entry (cmd_palette_menu_id, child_cmd_palette_menu_id);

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
BEFORE UPDATE OF root_cmd_palette_menu_id, cmd_palette_menu_id, child_cmd_palette_menu_id ON cmd_palette_menu_entry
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

CREATE TRIGGER terminal_layout_root_menu_insert
BEFORE INSERT ON terminal_layout
BEGIN
    SELECT RAISE(ABORT, 'terminal layout requires a root menu')
    WHERE NOT EXISTS (
        SELECT 1 FROM cmd_palette_menu WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
        AND root_cmd_palette_menu_id = cmd_palette_menu_id
    );
END;

CREATE TRIGGER terminal_layout_root_menu_update
BEFORE UPDATE OF cmd_palette_menu_id ON terminal_layout
BEGIN
    SELECT RAISE(ABORT, 'terminal layout requires a root menu')
    WHERE NOT EXISTS (
        SELECT 1 FROM cmd_palette_menu WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
        AND root_cmd_palette_menu_id = cmd_palette_menu_id
    );
END;

CREATE TRIGGER cmd_palette_menu_display_name_control_insert
BEFORE INSERT ON cmd_palette_menu
BEGIN
    SELECT RAISE(ABORT, 'command palette menu label contains a control character')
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

CREATE TRIGGER cmd_palette_menu_display_name_control_update
BEFORE UPDATE OF display_name ON cmd_palette_menu
BEGIN
    SELECT RAISE(ABORT, 'command palette menu label contains a control character')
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

